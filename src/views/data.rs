//! 视图数据装配：把工程里的 Java 源码扫描成工具窗口/搜索视图可直接渲染的端点集合。
//!
//! 这里只做「读文件 → 复用 spring 解析器 → 记录源码位置」的装配，不承载任何同步、
//! 网络或协议逻辑；扫描结果之后由服务层替换/补充（服务端同步状态等）。
//!
//! 纯函数（[`assemble`]、[`build_type_index`]、[`module_name_for`]、[`method_line`]）
//! 与 host 调用（[`scan_project`]、[`module_dirs`]、[`resolve_port`]）拆开，
//! 前者在 native 下单测覆盖。

use std::collections::BTreeMap;

use openidea_plugin::Error;
use openidea_plugin::host::Project;

use crate::spring::parser::{
    ControllerGroup, SpringEndpoint, TypeFieldInfo, TypeIndex, parse_classes_in_file,
};
use crate::spring::scanner::{ClassDecl, ParsedJavaFile, scan_source};

/// 单次扫描最多读取的 Java 文件数（防止超大工程在视图调用预算内失控）。
pub const MAX_JAVA_FILES: u32 = 4000;

/// 一个被扫描的源码文件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScannedSource {
    /// 工程内路径（`find_files` 返回的绝对路径）。
    pub path: String,
    pub text: String,
}

/// 端点对应的方法在源码中的位置（双击/回车跳转用；行号 0 基）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceLocation {
    pub path: String,
    pub line: u32,
}

/// 一次扫描的产出。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScanResult {
    pub groups: Vec<ControllerGroup>,
    /// `controller_qualified_name#method_name` → 源码位置。
    pub locations: BTreeMap<String, SourceLocation>,
}

impl ScanResult {
    /// 端点总数。
    pub fn endpoint_count(&self) -> usize {
        self.groups.iter().map(|g| g.endpoints.len()).sum()
    }

    /// 扫描到的模块名（去重升序）。
    pub fn modules(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .groups
            .iter()
            .map(|g| g.module_name.clone())
            .filter(|m| !m.is_empty())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// 某 Controller 方法的源码位置。
    pub fn location(&self, controller_qualified_name: &str, method_name: &str) -> Option<&SourceLocation> {
        self.locations.get(&location_key(controller_qualified_name, method_name))
    }
}

/// 状态栏里模块列表的展示摘要：超过 `max` 个时只保留前 `max` 个并以 `...` 结尾，
/// 避免大工程把十几个工程名全塞进状态栏（例如「上次扫描: … (a, b, c, d, ...)」）。
pub fn status_modules_summary(modules: &[String], max: usize) -> String {
    if modules.len() <= max {
        return modules.join(", ");
    }
    let mut out = modules[..max].join(", ");
    out.push_str(", ...");
    out
}

/// 源码位置表的键。
pub fn location_key(controller_qualified_name: &str, method_name: &str) -> String {
    format!("{controller_qualified_name}#{method_name}")
}

/// 由工程根路径得到工程名（末段目录名）。
pub fn project_name(root: &str) -> String {
    let trimmed = root.trim_end_matches('/');
    trimmed
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("project")
        .to_string()
}

/// 判断 `path` 属于哪个模块目录（最长前缀匹配），返回模块目录的末段名；
/// 不属于任何模块目录时返回 `default_name`。
pub fn module_name_for(path: &str, module_dirs: &[String], default_name: &str) -> String {
    let mut best: Option<&str> = None;
    for dir in module_dirs {
        let dir = dir.trim_end_matches('/');
        if dir.is_empty() {
            continue;
        }
        let prefix = format!("{dir}/");
        if path == dir || path.starts_with(&prefix) {
            if best.map(|b| b.len() < dir.len()).unwrap_or(true) {
                best = Some(dir);
            }
        }
    }
    match best.and_then(|dir| dir.rsplit('/').next()) {
        Some(name) if !name.is_empty() => name.to_string(),
        _ => default_name.to_string(),
    }
}

/// 收集所有类的全限定名 → 字段列表，作为跨文件复杂参数展开的类型索引。
pub fn build_type_index(files: &[ParsedJavaFile]) -> TypeIndex {
    let mut index = TypeIndex::new();
    for file in files {
        collect_type_fields(&file.classes, file, &mut index, 0);
    }
    index
}

fn collect_type_fields(
    classes: &[ClassDecl],
    file: &ParsedJavaFile,
    index: &mut TypeIndex,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    for class in classes {
        let fields = class
            .fields
            .iter()
            .map(|field| TypeFieldInfo {
                name: field.name.clone(),
                type_text: file.resolve_type(&field.r#type),
                is_static: field.is_static,
            })
            .collect::<Vec<_>>();
        if !fields.is_empty() {
            index.insert(class.qualified_name.clone(), fields);
        }
        collect_type_fields(&class.nested, file, index, depth + 1);
    }
}

/// 把已读入的文件文本组装成 Controller 分组 + 源码位置表。
pub fn assemble(sources: &[ScannedSource], module_dirs: &[String], default_module: &str) -> ScanResult {
    let parsed: Vec<(usize, ParsedJavaFile)> = sources
        .iter()
        .enumerate()
        .map(|(i, source)| (i, scan_source(&source.text)))
        .collect();

    let file_models: Vec<ParsedJavaFile> = parsed.iter().map(|(_, file)| file.clone()).collect();
    let index = build_type_index(&file_models);

    let mut groups: Vec<ControllerGroup> = Vec::new();
    for (i, file) in &parsed {
        let path = &sources[*i].path;
        let module = module_name_for(path, module_dirs, default_module);
        groups.extend(parse_classes_in_file(file, &module, &index));
    }
    groups.sort_by(|a, b| {
        a.module_name
            .cmp(&b.module_name)
            .then_with(|| a.controller_qualified_name.cmp(&b.controller_qualified_name))
    });

    let mut class_sources: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (i, file) in &parsed {
        collect_class_sources(&file.classes, &sources[*i].path, &sources[*i].text, &mut class_sources, 0);
    }

    let mut locations = BTreeMap::new();
    for group in &groups {
        let Some((path, text)) = class_sources.get(&group.controller_qualified_name) else {
            continue;
        };
        for endpoint in &group.endpoints {
            let key = location_key(&group.controller_qualified_name, &endpoint.method_name);
            locations.entry(key).or_insert_with(|| SourceLocation {
                path: path.clone(),
                line: method_line(text, &endpoint.method_name),
            });
        }
    }

    ScanResult { groups, locations }
}

fn collect_class_sources(
    classes: &[ClassDecl],
    path: &str,
    text: &str,
    out: &mut BTreeMap<String, (String, String)>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    for class in classes {
        out.entry(class.qualified_name.clone())
            .or_insert_with(|| (path.to_string(), text.to_string()));
        collect_class_sources(&class.nested, path, text, out, depth + 1);
    }
}

/// 在源码里定位方法声明所在行（0 基）；找不到时返回 0。
///
/// 轻量静态扫描没有 PSI 位置信息，这里按「标识符边界 + 紧跟 `(` + 非注释行」判定
/// 方法声明，足够把用户带到方法附近。
pub fn method_line(source: &str, method_name: &str) -> u32 {
    if method_name.is_empty() {
        return 0;
    }
    for (line_no, line) in source.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("//") || trimmed.starts_with('*') || trimmed.starts_with("/*") {
            continue;
        }
        let mut from = 0;
        while let Some(pos) = line[from..].find(method_name) {
            let start = from + pos;
            let before_ok = line[..start]
                .chars()
                .next_back()
                .map(|c| !is_ident_char(c))
                .unwrap_or(true);
            let rest = &line[start + method_name.len()..];
            let after_ok = rest.trim_start().starts_with('(');
            if before_ok && after_ok {
                return line_no as u32;
            }
            from = start + method_name.len();
        }
    }
    0
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// 由编辑器路径 + 光标行（0 基）定位当前所在方法的端点。
///
/// 在扫描结果里找「同文件、方法声明行 ≤ 光标行、且是该文件中最靠后的」那个方法，
/// 返回其所在分组与端点。用于 copy-* 命令：光标在方法体内的任一行都应命中该方法。
pub fn endpoint_at_cursor<'a>(
    scan: &'a ScanResult,
    editor_path: &str,
    cursor_line: u32,
) -> Option<(&'a ControllerGroup, &'a SpringEndpoint)> {
    let mut best: Option<(&'a str, &'a str, u32)> = None; // (qn, method, decl_line)
    for (key, location) in &scan.locations {
        if location.path != editor_path || location.line > cursor_line {
            continue;
        }
        let Some((controller, method)) = key.split_once('#') else {
            continue;
        };
        let better = best
            .map(|(_, _, line)| location.line > line)
            .unwrap_or(true);
        if better {
            best = Some((controller, method, location.line));
        }
    }
    let (controller_qualified_name, method_name, _) = best?;
    for group in &scan.groups {
        if group.controller_qualified_name != controller_qualified_name {
            continue;
        }
        if let Some(endpoint) = group
            .endpoints
            .iter()
            .find(|e| e.method_name == method_name)
        {
            return Some((group, endpoint));
        }
    }
    None
}

// ========================================================================
//  host 装配
// ========================================================================

/// 工程内包含 `pom.xml` / `build.gradle(.kts)` 的目录（模块根候选）。
pub fn module_dirs(project: &Project) -> Result<Vec<String>, Error> {
    let mut dirs: Vec<String> = Vec::new();
    for glob in ["**/pom.xml", "**/build.gradle", "**/build.gradle.kts"] {
        for path in project.find_files(glob, 500)? {
            if let Some((dir, _)) = path.rsplit_once('/') {
                if !dir.is_empty() {
                    dirs.push(dir.to_string());
                }
            }
        }
    }
    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

/// 扫描工程内全部 Java 源文件（跳过 `src/test`）。
pub fn scan_project(
    project: &Project,
    module_dirs: &[String],
    default_module: &str,
) -> Result<ScanResult, Error> {
    let paths = project.find_files("**/*.java", MAX_JAVA_FILES)?;
    let mut sources = Vec::new();
    for path in paths {
        if path.contains("/src/test/") {
            continue;
        }
        let text = project.read_file(&path)?;
        sources.push(ScannedSource { path, text });
    }
    Ok(assemble(&sources, module_dirs, default_module))
}

/// 从工程的 `application.yml/yaml/properties` 解析服务端口（端口解析规则在
/// [`crate::action::endpoint_url`]，此处只负责取文件内容）。
pub fn resolve_port(project: &Project) -> Result<u16, Error> {
    let mut files: Vec<(String, String)> = Vec::new();
    for name in ["application.yml", "application.yaml", "application.properties"] {
        for path in project.find_files(&format!("**/{name}"), 4)? {
            let content = project.read_file(&path)?;
            files.push((name.to_string(), content));
        }
    }
    Ok(crate::action::endpoint_url::resolve_port_from_files(&files))
}

/// 由当前编辑器文件路径推断所在模块名；没有打开文件时返回 `None`。
pub fn module_of_editor(
    editor_path: Option<&str>,
    module_dirs: &[String],
    default_module: &str,
) -> Option<String> {
    let path = editor_path?;
    if path.is_empty() {
        return None;
    }
    Some(module_name_for(path, module_dirs, default_module))
}

// ========================================================================
//  单测
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    const USER_CONTROLLER: &str = r#"
package com.example.api;

import com.example.api.CreateUserRequest;
import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/users")
public class UserController {
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }

    @PostMapping("/create")
    public String create(@RequestBody CreateUserRequest req) { return null; }
}
"#;

    #[test]
    fn status_modules_summary_keeps_short_list_intact() {
        let short: Vec<String> = vec!["a".into(), "b".into()];
        assert_eq!(status_modules_summary(&short, 3), "a, b");
        // 不超过阈值时原样返回，不追加省略号
        let three: Vec<String> = vec!["x".into(), "y".into(), "z".into()];
        assert_eq!(status_modules_summary(&three, 3), "x, y, z");
    }

    #[test]
    fn status_modules_summary_ellipsizes_long_lists() {
        let long: Vec<String> = (0..6).map(|i| format!("m{i}")).collect();
        assert_eq!(status_modules_summary(&long, 3), "m0, m1, m2, ...");
    }

    #[test]
    fn locate_method_declaration_line() {
        let line = method_line(USER_CONTROLLER, "create");
        let actual = USER_CONTROLLER.lines().nth(line as usize).unwrap();
        assert!(actual.contains("create("), "{actual}");
        // 注释里的同名调用不算声明
        let source = "class A {\n  // foo(1)\n  void foo() {}\n}\n";
        assert_eq!(method_line(source, "foo"), 2);
        assert_eq!(method_line(source, "missing"), 0);
    }

    #[test]
    fn endpoint_at_cursor_finds_nearest_method_in_file() {
        let sources = vec![ScannedSource {
            path: "/p/web/src/main/java/com/example/api/UserController.java".into(),
            text: USER_CONTROLLER.into(),
        }];
        let dirs = vec!["/p/web".to_string()];
        let scan = assemble(&sources, &dirs, "p");
        let path = "/p/web/src/main/java/com/example/api/UserController.java";

        // 光标在 list 方法体内（其声明行之后、create 声明行之前/等于）→ list
        let (group, endpoint) =
            endpoint_at_cursor(&scan, path, method_line(USER_CONTROLLER, "list") + 1)
                .expect("list endpoint");
        assert_eq!(endpoint.method_name, "list");
        assert_eq!(group.controller_qualified_name, "com.example.api.UserController");

        // 光标正好在 create 声明行 → create
        let (_, endpoint) = endpoint_at_cursor(&scan, path, method_line(USER_CONTROLLER, "create"))
            .expect("create endpoint");
        assert_eq!(endpoint.method_name, "create");

        // 光标在类声明之前（list 声明行之前）→ None
        assert!(endpoint_at_cursor(&scan, path, 0).is_none());

        // 别的文件 → None
        assert!(endpoint_at_cursor(&scan, "/other/A.java", 3).is_none());
    }

    #[test]
    fn module_name_uses_longest_prefix() {
        let dirs = vec![
            "/p".to_string(),
            "/p/order-service".to_string(),
            "/p/web".to_string(),
        ];
        assert_eq!(
            module_name_for("/p/order-service/src/main/java/A.java", &dirs, "p"),
            "order-service"
        );
        assert_eq!(module_name_for("/p/other/A.java", &dirs, "p"), "p");
        assert_eq!(module_name_for("/p/web/A.java", &dirs, "p"), "web");
        assert_eq!(module_name_for("/p/webish/A.java", &dirs, "p"), "p");
    }

    #[test]
    fn assembles_groups_locations_and_type_index() {
        let sources = vec![
            ScannedSource {
                path: "/p/web/src/main/java/com/example/api/UserController.java".into(),
                text: USER_CONTROLLER.into(),
            },
            ScannedSource {
                path: "/p/web/src/main/java/com/example/api/CreateUserRequest.java".into(),
                text: "package com.example.api;\npublic class CreateUserRequest {\n  private String name;\n  private Integer age;\n}\n".into(),
            },
        ];
        let dirs = vec!["/p/web".to_string()];
        let scan = assemble(&sources, &dirs, "p");
        assert_eq!(scan.groups.len(), 1);
        let group = &scan.groups[0];
        assert_eq!(group.module_name, "web");
        assert_eq!(group.endpoints.len(), 2);
        // @RequestBody 依赖跨文件类型索引展开
        let create = group
            .endpoints
            .iter()
            .find(|e| e.http_method.as_str() == "POST")
            .unwrap();
        let body = &create.parameters[0];
        let skeleton = body.body_json_skeleton.clone().unwrap_or_default();
        assert!(skeleton.contains("\"name\":\"\""), "{skeleton}");

        let location = scan
            .location("com.example.api.UserController", "create")
            .expect("location recorded");
        assert!(location.path.ends_with("UserController.java"));
        let line = USER_CONTROLLER.lines().nth(location.line as usize).unwrap();
        assert!(line.contains("create("), "{line}");
    }

    #[test]
    fn scan_project_reads_mock_files_and_skips_tests() {
        let host = MockHost::install();
        host.add_file(
            "web/src/main/java/com/example/api/UserController.java",
            USER_CONTROLLER,
        );
        host.add_file(
            "web/src/test/java/com/example/api/UserControllerTest.java",
            USER_CONTROLLER,
        );
        host.add_file("web/pom.xml", "<project/>");
        let project = host.invocation().project().expect("project");
        let dirs = module_dirs(&project).unwrap();
        assert_eq!(dirs, vec!["/project/web".to_string()]);
        let scan = scan_project(&project, &dirs, "project").unwrap();
        assert_eq!(scan.endpoint_count(), 2);
        // 只扫描 main 下的文件
        assert_eq!(scan.groups.len(), 1);
        assert_eq!(scan.modules(), vec!["web".to_string()]);
    }

    #[test]
    fn resolves_port_from_project_files() {
        let host = MockHost::install();
        host.add_file("app/src/main/resources/application.yml", "server:\n  port: 9091\n");
        let project = host.invocation().project().expect("project");
        assert_eq!(resolve_port(&project).unwrap(), 9091);
    }

    #[test]
    fn module_of_editor_requires_path() {
        let dirs = vec!["/p/web".to_string()];
        assert_eq!(module_of_editor(None, &dirs, "p"), None);
        assert_eq!(
            module_of_editor(Some("/p/web/A.java"), &dirs, "p").as_deref(),
            Some("web")
        );
    }
}
