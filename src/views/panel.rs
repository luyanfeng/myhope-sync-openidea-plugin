//! 工具窗口面板（`myhope-panel`）：把扫描结果渲染成可交互表格。
//!
//! Rust 侧是数据与持久化偏好（列显隐/列宽/项目选择）的权威，页面在初始数据上做
//! 滤镜/排序/勾选等交互，并把变化回传给 Rust 持久化。表格行为与旧 IntelliJ 插件
//! 1:1：冻结前列、两行标签、状态底色、排序、列宽拖拽、列显隐、过滤（`^` 排除）、
//! 双击跳源码、右键复制 URL/path/cURL/JSON。

use std::collections::{BTreeMap, BTreeSet};

use crate::spring::parser::{ControllerGroup, ParamSource, SpringEndpoint};
use crate::sync::model::SyncStatus;
use crate::views::data::{ScanResult, SourceLocation};
use crate::views::protocol::UiSnapshot;

/// 默认服务端口（解析不到 application.yml 时的兜底，与旧插件一致）。
pub const DEFAULT_PORT: u16 = 8080;

/// 可排序/可显隐的列定义。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnDef {
    pub id: &'static str,
    /// 是否可显隐（# 与复选框固定显示）。
    pub toggleable: bool,
    pub default_width: u32,
    pub min_width: u32,
}

/// 全部列（顺序即显示顺序）。
pub const COLUMNS: [ColumnDef; 7] = [
    ColumnDef { id: "index", toggleable: false, default_width: 60, min_width: 32 },
    ColumnDef { id: "check", toggleable: false, default_width: 44, min_width: 32 },
    ColumnDef { id: "path", toggleable: true, default_width: 300, min_width: 60 },
    ColumnDef { id: "controller", toggleable: true, default_width: 180, min_width: 60 },
    ColumnDef { id: "method", toggleable: true, default_width: 90, min_width: 70 },
    ColumnDef { id: "parameters", toggleable: true, default_width: 220, min_width: 60 },
    ColumnDef { id: "project", toggleable: true, default_width: 120, min_width: 60 },
];

/// 取列定义的便捷函数。
pub fn column_def(id: &str) -> Option<&'static ColumnDef> {
    COLUMNS.iter().find(|c| c.id == id)
}

/// 表格中的一行 = 一个 endpoint。
#[derive(Clone, Debug, PartialEq)]
pub struct PanelRow {
    pub key: String,
    pub index: usize,
    pub path: String,
    pub description: Option<String>,
    pub controller: String,
    pub api_tag: Option<String>,
    pub method: String,
    pub params: String,
    pub project: String,
    pub status: SyncStatus,
    pub source: Option<SourceLocation>,
}

/// 端点内存键（与 `sync::model::compute_endpoint_key` 同一格式：controller@module:METHOD:path）。
pub fn endpoint_key(group: &ControllerGroup, endpoint: &SpringEndpoint) -> String {
    format!(
        "{}@{}:{}:{}",
        group.controller_qualified_name,
        group.module_name,
        endpoint.http_method.as_str(),
        endpoint.full_path
    )
}

/// 由扫描结果组装表格行（未过卷过滤/排序，保持扫描顺序）。
pub fn build_panel_rows(scan: &ScanResult, statuses: &BTreeMap<String, SyncStatus>) -> Vec<PanelRow> {
    let mut rows = Vec::new();
    let mut index = 1usize;
    for group in &scan.groups {
        for endpoint in &group.endpoints {
            let key = endpoint_key(group, endpoint);
            let status = statuses
                .get(&key)
                .copied()
                .unwrap_or(SyncStatus::UNSYNCED);
            let source = scan
                .location(&group.controller_qualified_name, &endpoint.method_name)
                .cloned();
            rows.push(PanelRow {
                key,
                index,
                path: endpoint.full_path.clone(),
                description: endpoint.description.clone(),
                controller: group.controller_class_name.clone(),
                api_tag: group.api_tag.clone(),
                method: endpoint.http_method.as_str().to_string(),
                params: format_parameters(&endpoint.parameters, &endpoint.consumes),
                project: group.module_name.clone(),
                status,
                source,
            });
            index += 1;
        }
    }
    rows
}

/// 当前面板可见范围内被勾选的端点 key 集合。
///
/// 「可见」= 当前过滤关键字 + 「仅看已同步」+ 项目下拉选择（`snapshot.projects`，
/// 空=全部项目）共同决定的行；「勾选」= `snapshot.checked`。仅取交集，避免把
/// 其它项目/已过滤行里的历史勾选一起误带入同步（对齐旧插件
/// `getSelectedEndpointsWithGroups`：只遍历当前可见行取勾选）。
pub fn visible_checked_keys(scan: &ScanResult, snapshot: &UiSnapshot, statuses: &BTreeMap<String, SyncStatus>) -> BTreeSet<String> {
    build_panel_rows(scan, statuses)
        .into_iter()
        .filter(|r| row_matches(r, &snapshot.filter))
        .filter(|r| !snapshot.synced_only || r.status == SyncStatus::SYNCED)
        .filter(|r| snapshot.projects.is_empty() || snapshot.projects.iter().any(|p| p == &r.project))
        .filter(|r| snapshot.checked.iter().any(|k| k == &r.key))
        .map(|r| r.key)
        .collect()
}

/// 过滤：普通模式任一拍中目标列即保留；`^` 前缀为排除模式（同一目标列集合）。
/// 目标列 = path / controller / method / parameters / project。
pub fn row_matches(row: &PanelRow, filter: &str) -> bool {
    let raw = filter.trim();
    let exclude = raw.starts_with('^');
    let term = if exclude { &raw[1..] } else { raw };
    if term.is_empty() {
        return true;
    }
    let term = term.to_lowercase();
    let haystack = [
        row.path.as_str(),
        row.controller.as_str(),
        row.method.as_str(),
        row.params.as_str(),
        row.project.as_str(),
    ];
    let hit = haystack
        .iter()
        .any(|s| s.to_lowercase().contains(&term));
    if exclude {
        !hit
    } else {
        hit || row
            .description
            .as_deref()
            .map(|d| d.to_lowercase().contains(&term))
            .unwrap_or(false)
            || row
                .api_tag
                .as_deref()
                .map(|d| d.to_lowercase().contains(&term))
                .unwrap_or(false)
    }
}

/// 排序比较：序号列按数值，其余按列文本（小写）比较。
pub fn compare_rows(a: &PanelRow, b: &PanelRow, column: &str, descending: bool) -> std::cmp::Ordering {
    let ordering = match column {
        "index" => a.index.cmp(&b.index),
        _ => {
            let av = cell_text(a, column);
            let bv = cell_text(b, column);
            av.to_lowercase().cmp(&bv.to_lowercase())
        }
    };
    if descending {
        ordering.reverse()
    } else {
        ordering
    }
}

/// 某单元格的文本（用于排序与复制；Path/Controller 两行合并为「首行 第二行」）。
pub fn cell_text(row: &PanelRow, column: &str) -> String {
    match column {
        "path" => match (&row.description, &row.method) {
            (Some(desc), method) => format!("{} {}", row.path, method_plus_desc(method, desc)),
            (None, _) => row.path.clone(),
        },
        "controller" => match &row.api_tag {
            Some(tag) => format!("{} {}", row.controller, tag),
            None => row.controller.clone(),
        },
        "method" => row.method.clone(),
        "parameters" => row.params.clone(),
        "project" => row.project.clone(),
        _ => row.path.clone(),
    }
}

/// Path 列第二行小字的 method 标签展示（旧插件即方法标签第二行 + 描述小字）。
fn method_plus_desc(method: &str, desc: &str) -> String {
    format!("{method} {desc}")
}

/// 参数格式化（对 1:1 旧插件 `formatParameters`）：
/// - QUERY：`query: name=value&...`（form-data / form-urlencoded 时换前缀）
/// - BODY：`raw-json/form-data/form: {json 骨架}`
/// - HEADER：`header: a, b`
/// - PATH：不展示（已含在路径列）
/// 超长截断到 200 字符。
pub fn format_parameters(parameters: &[crate::spring::parser::EndpointParameter], consumes: &[String]) -> String {
    if parameters.is_empty() {
        return String::new();
    }
    let combined = consumes.join(" ").to_lowercase();
    let is_form_data = combined.contains("form-data") || combined.contains("multipart");
    let is_form_urlencoded = combined.contains("urlencoded") || combined.contains("x-www-form-urlencoded");

    let mut parts: Vec<String> = Vec::new();
    for source in [ParamSource::Query, ParamSource::Body, ParamSource::Header, ParamSource::Path] {
        let grouped: Vec<&crate::spring::parser::EndpointParameter> =
            parameters.iter().filter(|p| p.source == source).collect();
        if grouped.is_empty() {
            continue;
        }
        match source {
            ParamSource::Query => {
                let prefix = if is_form_data {
                    "form-data"
                } else if is_form_urlencoded {
                    "form"
                } else {
                    "query"
                };
                let items: Vec<String> = grouped
                    .iter()
                    .map(|param| {
                        if !param.object_fields.is_empty() {
                            param
                                .object_fields
                                .iter()
                                .map(|field| format!("{field}="))
                                .collect::<Vec<_>>()
                                .join("&")
                        } else {
                            let value = param.default_value.clone().unwrap_or_default();
                            format!("{}={}", param.name, value)
                        }
                    })
                    .collect();
                let joined = items.join("&");
                if !joined.is_empty() {
                    parts.push(format!("{prefix}: {joined}"));
                }
            }
            ParamSource::Body => {
                let prefix = resolve_body_prefix(consumes);
                for param in &grouped {
                    let skeleton = param
                        .body_json_skeleton
                        .as_deref()
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| format!("{{\"{}\":...}}", param.name));
                    parts.push(format!("{prefix}: {skeleton}"));
                }
            }
            ParamSource::Header => {
                let joined = grouped
                    .iter()
                    .map(|p| p.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                parts.push(format!("header: {joined}"));
            }
            ParamSource::Path => {}
        }
    }
    if parts.is_empty() {
        return String::new();
    }
    let result = parts.join(" | ");
    if result.len() > 200 {
        let mut truncated: String = result.chars().take(197).collect();
        truncated.push_str("...");
        truncated
    } else {
        result
    }
}

/// 依 consumes 推断 body 请求格式前缀。
pub fn resolve_body_prefix(consumes: &[String]) -> &'static str {
    let combined = consumes.join(" ").to_lowercase();
    if combined.contains("form-data") || combined.contains("multipart") {
        "form-data"
    } else if combined.contains("urlencoded") || combined.contains("x-www-form-urlencoded") {
        "form"
    } else {
        "raw-json"
    }
}

// ========================================================================
//  右键复制文本（URL / path / cURL / JSON）
// ========================================================================

/// 复制种类（对应右键菜单四项）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyKind {
    Url,
    Path,
    Curl,
    Json,
}

impl CopyKind {
    pub fn from_str(kind: &str) -> Option<Self> {
        Some(match kind {
            "url" => CopyKind::Url,
            "path" => CopyKind::Path,
            "curl" => CopyKind::Curl,
            "json" => CopyKind::Json,
            _ => return None,
        })
    }
}

/// 生成某端点某复制种类的文本。
///
/// - Url：`http://127.0.0.1:{port}{full_path}{query}`
/// - Path：`full_path`
/// - Curl：`curl -X METHOD 'url' [-H 'Content-Type: application/json' -d '模板'] [-H 'k: v'...]`
/// - Json：@RequestBody 的 JSON 模板（无 body 返回 `{}`）
pub fn build_copy_text(kind: CopyKind, endpoint: &SpringEndpoint, port: u16) -> Result<String, String> {
    let query = query_string(endpoint);
    let url = format!("http://127.0.0.1:{port}{}{query}", endpoint.full_path);
    let text = match kind {
        CopyKind::Url => url.clone(),
        CopyKind::Path => endpoint.full_path.clone(),
        CopyKind::Curl => curl_command(endpoint, &url),
        CopyKind::Json => json_template(endpoint).unwrap_or_else(|| "{}".to_string()),
    };
    Ok(text)
}

/// 表格内同步状态的展示串（SYNCED 绿 / MODIFIED 蓝、其余未同步，用于行底色判定）。
pub fn status_str(status: SyncStatus) -> &'static str {
    match status {
        SyncStatus::SYNCED => "SYNCED",
        SyncStatus::MODIFIED => "MODIFIED",
        SyncStatus::UNSYNCED => "UNSYNCED",
    }
}

/// 查询串（含 `?`）：required=false 跳过；有默认值 → name=value；否则 → name={name}。
pub fn query_string(endpoint: &SpringEndpoint) -> String {
    let parts: Vec<String> = endpoint
        .parameters
        .iter()
        .filter(|p| p.source == ParamSource::Query && p.required)
        .map(|p| {
            let value = p.default_value.clone().unwrap_or_else(|| format!("{{{}}}", p.name));
            format!("{}={}", p.name, value)
        })
        .collect();
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

/// 构造 curl 命令。
pub fn curl_command(endpoint: &SpringEndpoint, url_with_query: &str) -> String {
    let mut out = format!("curl -X {} '{url_with_query}'", endpoint.http_method.as_str());
    let body = endpoint
        .parameters
        .iter()
        .find(|p| p.source == ParamSource::Body)
        .and_then(|p| p.body_json_template.clone());
    if let Some(template) = body {
        out.push_str(" -H 'Content-Type: application/json' -d '");
        out.push_str(&template);
        out.push('\'');
    }
    for param in endpoint
        .parameters
        .iter()
        .filter(|p| p.source == ParamSource::Header)
    {
        out.push_str(" -H '");
        out.push_str(&param.name);
        out.push_str(": ");
        out.push_str(param.default_value.clone().unwrap_or_default().as_str());
        out.push('\'');
    }
    out
}

/// @RequestBody 的 JSON 模板（真实占位值）。
pub fn json_template(endpoint: &SpringEndpoint) -> Option<String> {
    endpoint
        .parameters
        .iter()
        .find(|p| p.source == ParamSource::Body)
        .and_then(|p| p.body_json_template.clone())
}

// ========================================================================
//  单测
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::parser::{EndpointParameter, HttpMethod, SpringEndpoint};
    use crate::views::data::{ScannedSource, assemble};

    fn sample_scan() -> ScanResult {
        let sources = vec![ScannedSource {
            path: "/p/web/src/main/java/com/example/api/UserController.java".into(),
            text: r#"
package com.example.api;
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api/users")
public class UserController {
    @ApiOperation("用户列表")
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }
    @PostMapping("/create")
    public String create(@RequestBody CreateUserRequest req, @RequestHeader("X-Token") String token) { return null; }
}
"#
            .into(),
        }];
        assemble(&sources, &["/p/web".to_string()], "p")
    }

    fn sample_endpoint() -> SpringEndpoint {
        SpringEndpoint {
            controller_class_name: "UserController".into(),
            controller_class_qualified_name: "com.example.api.UserController".into(),
            method_name: "list".into(),
            http_method: HttpMethod::Get,
            path: "/list".into(),
            full_path: "/api/users/list".into(),
            description: None,
            parameters: vec![
                EndpointParameter {
                    name: "page".into(),
                    r#type: "java.lang.Integer".into(),
                    source: ParamSource::Query,
                    required: true,
                    default_value: Some("1".into()),
                    description: None,
                    body_json_skeleton: None,
                    body_json_template: None,
                    object_fields: vec![],
                    is_multipart_file: false,
                },
                EndpointParameter {
                    name: "token".into(),
                    r#type: "java.lang.String".into(),
                    source: ParamSource::Header,
                    required: true,
                    default_value: Some("abc".into()),
                    description: None,
                    body_json_skeleton: None,
                    body_json_template: None,
                    object_fields: vec![],
                    is_multipart_file: false,
                },
            ],
            consumes: vec![],
        }
    }

    #[test]
    fn builds_rows_with_sources_and_keys() {
        let scan = sample_scan();
        let rows = build_panel_rows(&scan, &BTreeMap::new());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].index, 1);
        assert_eq!(rows[0].path, "/api/users/list");
        assert_eq!(rows[0].method, "GET");
        assert_eq!(rows[0].project, "web");
        assert_eq!(rows[0].status, SyncStatus::UNSYNCED);
        assert!(rows[0].source.is_some());
        assert!(rows[0].key.contains("GET:/api/users/list"));
    }

    #[test]
    fn formats_parameters_columns() {
        let scan = sample_scan();
        let rows = build_panel_rows(&scan, &BTreeMap::new());
        let create = rows.iter().find(|r| r.path.contains("/create")).unwrap();
        // BODY 骨架 + HEADER
        assert!(create.params.contains("raw-json:"), "{}", create.params);
        assert!(create.params.contains("header: token"), "{}", create.params);
    }

    #[test]
    fn filters_are_not_case_sensitive_and_support_exclude() {
        let scan = sample_scan();
        let rows = build_panel_rows(&scan, &BTreeMap::new());
        assert!(row_matches(&rows[0], "USERS"));
        assert!(row_matches(&rows[0], "/list"));
        assert!(!row_matches(&rows[0], "^/list"));
        assert!(row_matches(&rows[1], "^/list"), "create 应命中排除模式取反");
        // 描述也参与普通搜索
        assert!(row_matches(&rows[0], "用户列表"));
        // 空串
        assert!(row_matches(&rows[0], ""));
        assert!(row_matches(&rows[0], "  "));
    }

    #[test]
    fn compares_rows_by_numeric_and_text() {
        let scan = sample_scan();
        let rows = build_panel_rows(&scan, &BTreeMap::new());
        assert_eq!(compare_rows(&rows[0], &rows[1], "index", false), std::cmp::Ordering::Less);
        assert_eq!(compare_rows(&rows[0], &rows[1], "index", true), std::cmp::Ordering::Greater);
        // path: /api/users/create < /api/users/list（按首字串序升序）
        let asc = compare_rows(&rows[1], &rows[0], "path", false);
        assert!(asc.is_lt());
        let desc = compare_rows(&rows[1], &rows[0], "path", true);
        assert!(desc.is_gt());
    }

    #[test]
    fn copy_text_builders() {
        let endpoint = sample_endpoint();
        assert_eq!(query_string(&endpoint), "?page=1");
        let curl = curl_command(&endpoint, "http://127.0.0.1:8080/api/users/list?page=1");
        assert!(curl.starts_with("curl -X GET 'http://127.0.0.1:8080/api/users/list?page=1'"));
        assert!(curl.contains("-H 'token: abc'"));
        assert_eq!(
            build_copy_text(CopyKind::Path, &endpoint, 8080).unwrap(),
            "/api/users/list"
        );
        assert_eq!(
            build_copy_text(CopyKind::Url, &endpoint, 8080).unwrap(),
            "http://127.0.0.1:8080/api/users/list?page=1"
        );
        // 无 body 时 JSON 模板为 {}
        assert_eq!(build_copy_text(CopyKind::Json, &endpoint, 8080).unwrap(), "{}");
        assert_eq!(CopyKind::from_str("curl"), Some(CopyKind::Curl));
        assert_eq!(CopyKind::from_str("nope"), None);
    }

    #[test]
    fn body_json_curl_uses_template() {
        let mut endpoint = sample_endpoint();
        endpoint.http_method = HttpMethod::Post;
        endpoint.full_path = "/api/users/create".into();
        endpoint.parameters = vec![EndpointParameter {
            name: "req".into(),
            r#type: "com.example.api.CreateUserRequest".into(),
            source: ParamSource::Body,
            required: true,
            default_value: None,
            description: None,
            body_json_skeleton: Some("{\"name\":\"\"}".into()),
            body_json_template: Some("{\"name\":\"\"}".into()),
            object_fields: vec![],
            is_multipart_file: false,
        }];
        let text = build_copy_text(CopyKind::Curl, &endpoint, 9090).unwrap();
        assert!(text.contains("-X POST 'http://127.0.0.1:9090/api/users/create'"));
        assert!(text.contains("-H 'Content-Type: application/json' -d '{\"name\":\"\"}'"));
        assert_eq!(build_copy_text(CopyKind::Json, &endpoint, 9090).unwrap(), "{\"name\":\"\"}");
    }

    #[test]
    fn parameters_truncated_at_200() {
        let mut endpoint = sample_endpoint();
        endpoint.parameters = (0..30)
            .map(|i| EndpointParameter {
                name: format!("field_with_a_rather_long_name_{i}"),
                r#type: "java.lang.String".into(),
                source: ParamSource::Query,
                required: true,
                default_value: None,
                description: None,
                body_json_skeleton: None,
                body_json_template: None,
                object_fields: vec![],
                is_multipart_file: false,
            })
            .collect();
        let text = format_parameters(&endpoint.parameters, &[]);
        assert!(text.ends_with("..."));
        assert!(text.chars().count() <= 200);
    }

    #[test]
    fn body_prefix_from_consumes() {
        assert_eq!(resolve_body_prefix(&[]), "raw-json");
        assert_eq!(resolve_body_prefix(&["multipart/form-data".into()]), "form-data");
        assert_eq!(resolve_body_prefix(&["application/x-www-form-urlencoded".into()]), "form");
    }
}
