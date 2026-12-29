//! Spring Controller 组装层（对应原 `SpringControllerParser.kt` 的组装逻辑）。
//!
//! [scanner] 负责从 Java 源码逐字符提取结构（类/方法/参数/注解），本模块把扫描结果
//! 组装成 [ControllerGroup]（每 Controller 一组端点）。跨文件的复杂对象字段解析
//! （@RequestBody JSON 骨架/模板、query 对象字段展开）通过 [TypeIndex] 注入，
//! 由调用方（文件扫描聚合）提供"全限定名 → 字段"映射，与任务决策一致（复杂类型懒解析）。

use crate::spring::scanner::{AnnotationDecl, AttrValue, ClassDecl, MethodDecl, ParamDecl, ParsedJavaFile, generic_base};

// ========================================================================
//  常量表（对应原文件顶部的 companion object 常量）
// ========================================================================

pub const ANNOTATION_REST_CONTROLLER: &str = "org.springframework.web.bind.annotation.RestController";
pub const ANNOTATION_CONTROLLER: &str = "org.springframework.web.bind.annotation.Controller";
pub const ANNOTATION_REQUEST_MAPPING: &str = "org.springframework.web.bind.annotation.RequestMapping";
pub const ANNOTATION_GET_MAPPING: &str = "org.springframework.web.bind.annotation.GetMapping";
pub const ANNOTATION_POST_MAPPING: &str = "org.springframework.web.bind.annotation.PostMapping";
pub const ANNOTATION_PUT_MAPPING: &str = "org.springframework.web.bind.annotation.PutMapping";
pub const ANNOTATION_DELETE_MAPPING: &str = "org.springframework.web.bind.annotation.DeleteMapping";
pub const ANNOTATION_PATCH_MAPPING: &str = "org.springframework.web.bind.annotation.PatchMapping";
pub const ANNOTATION_PATH_VARIABLE: &str = "org.springframework.web.bind.annotation.PathVariable";
pub const ANNOTATION_REQUEST_PARAM: &str = "org.springframework.web.bind.annotation.RequestParam";
pub const ANNOTATION_REQUEST_BODY: &str = "org.springframework.web.bind.annotation.RequestBody";
pub const ANNOTATION_REQUEST_HEADER: &str = "org.springframework.web.bind.annotation.RequestHeader";
pub const ANNOTATION_API: &str = "io.swagger.annotations.Api";
pub const ANNOTATION_API_OPERATION: &str = "io.swagger.annotations.ApiOperation";
pub const ANNOTATION_OPERATION_V3: &str = "io.swagger.v3.oas.annotations.Operation";

pub const JSON_SKELETON_MAX_DEPTH: usize = 4;

/// Multipart 文件类型（参数判定 `isMultipartFile`）。
pub const MULTIPART_FILE_TYPES: &[&str] = &[
    "org.springframework.web.multipart.MultipartFile",
    "org.springframework.web.multipart.commons.CommonsMultipartFile",
];

/// 原始/JDK 值类型前缀判定用集合（canonical 起始段）。
const PRIMITIVE_TYPES: &[&str] = &["byte", "short", "int", "long", "float", "double", "boolean", "char"];
const JDK_VALUE_PREFIXES: &[&str] = &["java.lang.", "java.math.", "java.time."];
const JDK_VALUE_EQUALS: &[&str] = &["java.util.Date", "java.util.UUID"];
const COLLECTION_TYPES: &[&str] = &[
    "java.util.List", "java.util.ArrayList", "java.util.LinkedList", "java.util.Vector",
    "java.util.Set", "java.util.HashSet", "java.util.LinkedHashSet", "java.util.TreeSet",
    "java.util.Collection", "java.util.Queue", "java.util.Deque",
];
const MAP_TYPES: &[&str] = &[
    "java.util.Map", "java.util.HashMap", "java.util.LinkedHashMap", "java.util.TreeMap",
    "java.util.concurrent.ConcurrentHashMap",
];

// ========================================================================
//  数据模型（对应 `model/SpringEndpoint.kt`）
// ========================================================================

/// HTTP 方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Delete,
    Patch,
    Head,
    Options,
    Trace,
}

impl HttpMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Delete => "DELETE",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Head => "HEAD",
            HttpMethod::Options => "OPTIONS",
            HttpMethod::Trace => "TRACE",
        }
    }
}

/// 参数来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamSource {
    Path,
    Query,
    Body,
    Header,
}

impl ParamSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            ParamSource::Path => "PATH",
            ParamSource::Query => "QUERY",
            ParamSource::Body => "BODY",
            ParamSource::Header => "HEADER",
        }
    }
}

/// 端点参数。
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointParameter {
    pub name: String,
    pub r#type: String,
    pub source: ParamSource,
    pub required: bool,
    pub default_value: Option<String>,
    pub description: Option<String>,
    /// @RequestBody 类型递归解析后的 JSON 骨架展示字符串
    pub body_json_skeleton: Option<String>,
    /// @RequestBody 同步用 JSON 模板（真实占位值）
    pub body_json_template: Option<String>,
    /// 复杂对象（非 @RequestBody）展开的字段名
    pub object_fields: Vec<String>,
    pub is_multipart_file: bool,
}

/// 从 Spring Controller 解析出的端点。
#[derive(Debug, Clone, PartialEq)]
pub struct SpringEndpoint {
    pub controller_class_name: String,
    pub controller_class_qualified_name: String,
    pub method_name: String,
    pub http_method: HttpMethod,
    pub path: String,
    pub full_path: String,
    pub description: Option<String>,
    pub parameters: Vec<EndpointParameter>,
    pub consumes: Vec<String>,
}

/// 按 Controller 分组的端点集合。
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerGroup {
    pub controller_class_name: String,
    pub controller_qualified_name: String,
    pub class_level_path: Option<String>,
    pub module_name: String,
    pub endpoints: Vec<SpringEndpoint>,
    pub api_tag: Option<String>,
}

// ========================================================================
//  跨文件类型索引（复杂对象懒解析入口）
// ========================================================================

/// 复杂对象类型解析所需的字段信息。
#[derive(Debug, Clone, PartialEq)]
pub struct TypeFieldInfo {
    pub name: String,
    pub type_text: String,
    pub is_static: bool,
}

/// 全限定类型名 → 字段列表（含继承字段由调用方合并）。
pub type TypeIndex = std::collections::HashMap<String, Vec<TypeFieldInfo>>;

/// 是否复杂对象类型（JDK 值类型 / 集合 / Map / 数组 → 简单）。
pub fn is_expandable_object_type(qn: &str, is_enum: bool) -> bool {
    if is_enum {
        return false;
    }
    if is_jdk_value_type(qn) {
        return false;
    }
    let base = generic_base(qn);
    if COLLECTION_TYPES.contains(&base.as_str()) || MAP_TYPES.contains(&base.as_str()) {
        return false;
    }
    true
}

/// 是否 JDK 值类型（按 canonical 判定，对应 isJdkValueType）。
fn is_jdk_value_type(canonical: &str) -> bool {
    let base = canonical.split('<').next().unwrap_or(canonical).trim();
    if PRIMITIVE_TYPES.contains(&base) {
        return true;
    }
    if JDK_VALUE_EQUALS.contains(&base) {
        return true;
    }
    if JDK_VALUE_PREFIXES.iter().any(|p| base.starts_with(p)) {
        return true;
    }
    // 简单名容错（如类型索引中存了 `String`/`Integer`）
    matches!(
        base,
        "String" | "StringBuilder" | "StringBuffer" | "Integer" | "Long" | "Short" | "Byte"
            | "Boolean" | "Float" | "Double" | "Character" | "Number" | "Object"
            | "Date" | "LocalDate" | "LocalTime" | "LocalDateTime" | "Instant" | "UUID"
            | "BigDecimal" | "BigInteger"
    )
}

/// 简单 JDK 名 → 全限定名（供骨架/模板判定复用；非 JDK 简单名保持原样）。
fn canonicalize_jdk(name: &str) -> &str {
    match name {
        "String" => "java.lang.String",
        "StringBuilder" => "java.lang.StringBuilder",
        "StringBuffer" => "java.lang.StringBuffer",
        "Integer" => "java.lang.Integer",
        "Long" => "java.lang.Long",
        "Short" => "java.lang.Short",
        "Byte" => "java.lang.Byte",
        "Boolean" => "java.lang.Boolean",
        "Float" => "java.lang.Float",
        "Double" => "java.lang.Double",
        "Character" => "java.lang.Character",
        "Number" => "java.lang.Number",
        "Object" => "java.lang.Object",
        "Date" => "java.util.Date",
        "UUID" => "java.util.UUID",
        "BigDecimal" => "java.math.BigDecimal",
        "BigInteger" => "java.math.BigInteger",
        _ => name,
    }
}

// ========================================================================
//  组装层
// ========================================================================

/// 判断一个类是否为 Spring Controller（有 @RestController / @Controller）。
pub fn is_spring_controller(cls: &ClassDecl) -> bool {
    cls.has_annotation(ANNOTATION_REST_CONTROLLER, "RestController")
        || cls.has_annotation(ANNOTATION_CONTROLLER, "Controller")
}

/// 把单文件解析结果中的类组装成 [ControllerGroup]（不含跨文件类型解析，index 可为空）。
pub fn parse_classes_in_file(
    file: &ParsedJavaFile,
    module_name: &str,
    index: &TypeIndex,
) -> Vec<ControllerGroup> {
    let mut groups = Vec::new();
    collect_groups(&file.classes, file, module_name, index, &mut groups, 0);
    groups.sort_by(|a, b| a.controller_qualified_name.cmp(&b.controller_qualified_name));
    groups
}

fn collect_groups(
    classes: &[ClassDecl],
    file: &ParsedJavaFile,
    module_name: &str,
    index: &TypeIndex,
    out: &mut Vec<ControllerGroup>,
    depth: usize,
) {
    if depth > 32 {
        return;
    }
    for cls in classes {
        if is_spring_controller(cls) {
            if let Some(group) = parse_controller_class(cls, file, module_name, index) {
                out.push(group);
            }
        }
        collect_groups(&cls.nested, file, module_name, index, out, depth + 1);
    }
}

/// 解析单个 Controller 类为 [ControllerGroup]（对应 parseControllerClass）。
pub fn parse_controller_class(
    cls: &ClassDecl,
    file: &ParsedJavaFile,
    module_name: &str,
    index: &TypeIndex,
) -> Option<ControllerGroup> {
    let class_level_paths = extract_class_level_paths(cls);
    let api_tag = extract_api_tag(cls);

    let mut endpoints = Vec::new();
    for method in &cls.methods {
        endpoints.extend(parse_method_endpoints(method, cls, file, &class_level_paths, index));
    }

    if endpoints.is_empty() {
        return None;
    }

    Some(ControllerGroup {
        controller_class_name: cls.simple_name.clone(),
        controller_qualified_name: cls.qualified_name.clone(),
        // 集合标题只取首个类级路径
        class_level_path: class_level_paths
            .first()
            .filter(|p| !p.is_empty())
            .cloned(),
        module_name: module_name.to_string(),
        endpoints,
        api_tag,
    })
}

/// 从类注解 @RequestMapping 提取路径前缀列表（value/path，单值或数组）。
fn extract_class_level_paths(cls: &ClassDecl) -> Vec<String> {
    let Some(ann) = cls.annotation(ANNOTATION_REQUEST_MAPPING) else {
        return Vec::new();
    };
    get_paths_from_annotation(ann)
}

/// 从类上提取 @Api 注解 value/tags 作为分组标题。
fn extract_api_tag(cls: &ClassDecl) -> Option<String> {
    let ann = cls.annotation(ANNOTATION_API)?;
    // 优先 value（简写或具名都可命中 attr("value")）
    if let Some(v) = ann.attr("value") {
        let value = attr_value_to_string(v);
        if !value.is_empty() {
            return Some(value);
        }
    }
    // tags 数组首个或单值
    if let Some(tags) = ann.attr("tags") {
        match tags {
            AttrValue::StrArray(items) => {
                let first = items.first().cloned().unwrap_or_default();
                if !first.is_empty() {
                    return Some(first);
                }
            }
            other => {
                let tag = attr_value_to_string(other);
                if !tag.is_empty() {
                    return Some(tag);
                }
            }
        }
    }
    None
}

/// 解析方法上的 HTTP 映射注解为端点列表（笛卡尔积：类路径 × 方法路径 × HTTP 方法）。
fn parse_method_endpoints(
    method: &MethodDecl,
    cls: &ClassDecl,
    file: &ParsedJavaFile,
    class_level_paths: &[String],
    index: &TypeIndex,
) -> Vec<SpringEndpoint> {
    let mut endpoints = Vec::new();
    let description = extract_api_description(method);
    let class_paths: Vec<&str> = if class_level_paths.is_empty() {
        vec![""]
    } else {
        class_level_paths.iter().map(|s| s.as_str()).collect()
    };

    for annotation in &method.annotations {
        let Some((http_methods, method_paths)) = resolve_http_mapping(annotation) else {
            continue;
        };
        let method_path_list: Vec<&str> = if method_paths.is_empty() {
            vec![""]
        } else {
            method_paths.iter().map(|s| s.as_str()).collect()
        };

        let parameters = parse_method_parameters(method, file, index);
        let consumes = extract_string_array_attribute(annotation, "consumes");

        for class_path in &class_paths {
            for method_path in &method_path_list {
                let full_path = build_full_path(class_path, method_path);
                for http_method in &http_methods {
                    endpoints.push(SpringEndpoint {
                        controller_class_name: cls.simple_name.clone(),
                        controller_class_qualified_name: cls.qualified_name.clone(),
                        method_name: method.name.clone(),
                        http_method: *http_method,
                        path: method_path.to_string(),
                        full_path: full_path.clone(),
                        description: description.clone(),
                        parameters: parameters.clone(),
                        consumes: consumes.clone(),
                    });
                }
            }
        }
    }
    endpoints
}

/// 从方法注解提取 API 描述（@ApiOperation value / @Operation summary）。
fn extract_api_description(method: &MethodDecl) -> Option<String> {
    for ann in &method.annotations {
        let attr_name = match ann.qualified_name.as_str() {
            ANNOTATION_API_OPERATION => "value",
            ANNOTATION_OPERATION_V3 => "summary",
            _ => continue,
        };
        if let Some(v) = ann.attr(attr_name) {
            let text = attr_value_to_string(v);
            if !text.is_empty() {
                return Some(text);
            }
        }
    }
    None
}

/// 将 HTTP 映射注解解析为 (HTTP 方法列表, 路径列表)。
fn resolve_http_mapping(annotation: &AnnotationDecl) -> Option<(Vec<HttpMethod>, Vec<String>)> {
    let paths = get_paths_from_annotation(annotation);
    match annotation.qualified_name.as_str() {
        ANNOTATION_REQUEST_MAPPING => {
            let methods = get_http_methods_from_request_mapping(annotation);
            Some((methods, paths))
        }
        ANNOTATION_GET_MAPPING => Some((vec![HttpMethod::Get], paths)),
        ANNOTATION_POST_MAPPING => Some((vec![HttpMethod::Post], paths)),
        ANNOTATION_PUT_MAPPING => Some((vec![HttpMethod::Put], paths)),
        ANNOTATION_DELETE_MAPPING => Some((vec![HttpMethod::Delete], paths)),
        ANNOTATION_PATCH_MAPPING => Some((vec![HttpMethod::Patch], paths)),
        _ => None,
    }
}

/// @RequestMapping 的 method 属性解析（默认 GET；数组取首个可识别项）。
fn get_http_methods_from_request_mapping(annotation: &AnnotationDecl) -> Vec<HttpMethod> {
    let Some(method_attr) = annotation.attr("method") else {
        return vec![HttpMethod::Get];
    };
    match method_attr {
        AttrValue::StrArray(items) => items
            .iter()
            .filter_map(|e| parse_request_method_enum(e))
            .collect(),
        other => {
            let s = attr_value_to_string(other);
            parse_request_method_enum(&s).into_iter().collect()
        }
    }
}

/// 把 `RequestMethod.GET` 等枚举名解析为 [HttpMethod]。
fn parse_request_method_enum(enum_name: &str) -> Option<HttpMethod> {
    let name = enum_name.trim().to_ascii_uppercase();
    let name = name.rsplit('.').next().unwrap_or(&name).to_string();
    match name.as_str() {
        "GET" => Some(HttpMethod::Get),
        "POST" => Some(HttpMethod::Post),
        "PUT" => Some(HttpMethod::Put),
        "DELETE" => Some(HttpMethod::Delete),
        "PATCH" => Some(HttpMethod::Patch),
        "HEAD" => Some(HttpMethod::Head),
        "OPTIONS" => Some(HttpMethod::Options),
        "TRACE" => Some(HttpMethod::Trace),
        _ => None,
    }
}

/// 拼接类级路径与方法路径。
fn build_full_path(class_level_path: &str, method_path: &str) -> String {
    let class_part = class_level_path.trim_matches('/');
    let method_part = method_path.trim_matches('/');
    match (class_part.is_empty(), method_part.is_empty()) {
        (true, true) => "/".to_string(),
        (true, false) => format!("/{method_part}"),
        (false, true) => format!("/{class_part}"),
        (false, false) => format!("/{class_part}/{method_part}"),
    }
}

/// 解析方法参数列表。
fn parse_method_parameters(method: &MethodDecl, file: &ParsedJavaFile, index: &TypeIndex) -> Vec<EndpointParameter> {
    method
        .parameters
        .iter()
        .filter_map(|p| parse_single_parameter(p, file, index))
        .collect()
}

/// 解析单个参数（Spring 注解 → 来源；无注解默认 QUERY/required）。
fn parse_single_parameter(param: &ParamDecl, file: &ParsedJavaFile, index: &TypeIndex) -> Option<EndpointParameter> {
    let param_name = param.name.clone();
    let param_type = param.r#type.clone();
    let canonical = file.resolve_type(&param.r#type);

    // 参数注解与来源映射
    let annotation_mappings = [
        (ANNOTATION_PATH_VARIABLE, ParamSource::Path),
        (ANNOTATION_REQUEST_PARAM, ParamSource::Query),
        (ANNOTATION_REQUEST_BODY, ParamSource::Body),
        (ANNOTATION_REQUEST_HEADER, ParamSource::Header),
    ];

    let matched = param
        .annotations
        .iter()
        .find(|a| annotation_mappings.iter().any(|(qn, _)| *qn == a.qualified_name));

    if let Some(ann) = matched {
        let source = annotation_mappings
            .iter()
            .find(|(qn, _)| *qn == ann.qualified_name)
            .map(|(_, s)| *s)
            .unwrap_or(ParamSource::Query);

        let required = ann
            .attr("required")
            .and_then(attr_value_to_bool)
            .unwrap_or(true);

        let default_value = ann
            .attr("defaultValue")
            .map(attr_value_to_string)
            .filter(|s| !s.is_empty());

        // @PathVariable / @RequestParam 的 value/name 显式名
        let explicit_name = if matches!(source, ParamSource::Path | ParamSource::Query) {
            ann.attr("value")
                .map(attr_value_to_string)
                .filter(|s| !s.is_empty())
                .or_else(|| ann.attr("name").map(attr_value_to_string).filter(|s| !s.is_empty()))
        } else {
            None
        };

        let body_json_skeleton = if source == ParamSource::Body {
            resolve_body_json_skeleton(&canonical, index, 0)
        } else {
            None
        };
        let body_json_template = if source == ParamSource::Body {
            resolve_body_json_template(&canonical, index, 0)
        } else {
            None
        };

        let object_fields = if source == ParamSource::Body {
            Vec::new()
        } else {
            resolve_complex_object_field_names(&canonical, index)
        };

        return Some(EndpointParameter {
            name: explicit_name.clone().filter(|n| !n.is_empty()).unwrap_or(param_name),
            r#type: param_type,
            source,
            required,
            description: None,
            default_value,
            body_json_skeleton,
            body_json_template,
            object_fields,
            is_multipart_file: MULTIPART_FILE_TYPES.iter().any(|t| canonical.as_str() == *t),
        });
    }

    // 无匹配注解 → @RequestParam（默认）
    let object_fields = resolve_complex_object_field_names(&canonical, index);
    Some(EndpointParameter {
        name: param_name,
        r#type: param_type,
        source: ParamSource::Query,
        required: true,
        description: None,
        default_value: None,
        body_json_skeleton: None,
        body_json_template: None,
        object_fields,
        is_multipart_file: MULTIPART_FILE_TYPES.iter().any(|t| canonical.as_str() == *t),
    })
}

// ========================================================================
//  复杂对象展开 / JSON 骨架与模板
// ========================================================================

/// 递归解析 @RequestBody 类型为 JSON 骨架展示字符串。
pub fn resolve_body_json_skeleton(canonical: &str, index: &TypeIndex, depth: usize) -> Option<String> {
    if depth > JSON_SKELETON_MAX_DEPTH {
        return Some("\"...\"".to_string());
    }
    let base = generic_base(canonical);
    let base_canon = canonicalize_jdk(&base);

    // 1. 原始/JDK 值类型
    if is_jdk_value_type(canonical) {
        // 规范化为全限定名以便类型 → 占位值映射
        let norm = if base_canon != &base {
            let rest = canonical[base.len()..].to_string();
            format!("{base_canon}{rest}")
        } else {
            canonical.to_string()
        };
        return Some(type_to_simple_skeleton(&norm));
    }
    // 2. 数组 → [...]
    if canonical.trim().ends_with("[]") {
        let el = canonical.trim().trim_end_matches("[]");
        let inner = resolve_body_json_skeleton(el, index, depth + 1).unwrap_or_else(|| "\"\"".to_string());
        return Some(format!("[{inner}]"));
    }
    // 3. 集合 → [...]
    if COLLECTION_TYPES.contains(&base.as_str()) {
        let el_display =
            if let Some(lt) = generic_param(canonical) {
                resolve_body_json_skeleton(&lt, index, depth + 1).unwrap_or_else(|| "\"\"".to_string())
            } else {
                "\"\"".to_string()
            };
        return Some(format!("[{el_display}]"));
    }
    // 4. Map → {}
    if MAP_TYPES.contains(&base.as_str()) {
        return Some("{}".to_string());
    }
    // 5. 枚举 / 复杂对象：查类型索引展开非静态字段
    let fields = index
        .get(&base)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| !f.is_static)
        .collect::<Vec<_>>();
    if fields.is_empty() {
        return Some("{}".to_string());
    }
    let entries = fields
        .iter()
        .map(|f| {
            let skeleton = resolve_body_json_skeleton(&f.type_text, index, depth + 1)
                .unwrap_or_else(|| "\"\"".to_string());
            format!("\"{}\":{skeleton}", f.name)
        })
        .collect::<Vec<_>>()
        .join(",");
    Some(format!("{{{entries}}}"))
}

/// 简单类型 JSON 骨架占位（String→""，数字→1，布尔→true）。
fn type_to_simple_skeleton(canonical: &str) -> String {
    match canonical {
        "java.lang.String" | "java.lang.Character" | "char" => "\"\"".to_string(),
        "boolean" | "java.lang.Boolean" => "true".to_string(),
        "float" | "double" | "java.lang.Float" | "java.lang.Double" => "1.0".to_string(),
        "long" | "java.lang.Long" | "int" | "java.lang.Integer" | "short" | "java.lang.Short"
        | "byte" | "java.lang.Byte" => "1".to_string(),
        _ => {
            if canonical.starts_with("java.math.BigDecimal") || canonical.starts_with("java.math.BigInteger") {
                "1".to_string()
            } else {
                "\"\"".to_string()
            }
        }
    }
}

/// 递归解析 @RequestBody 类型为 JSON 同步模板（真实占位值）。
pub fn resolve_body_json_template(canonical: &str, index: &TypeIndex, depth: usize) -> Option<String> {
    if depth > JSON_SKELETON_MAX_DEPTH {
        return Some("\"…\"".to_string());
    }
    let base = generic_base(canonical);
    let base_canon = canonicalize_jdk(&base);

    // 1. 简单类型 → 真实占位值
    if is_jdk_value_type(canonical) {
        let norm = if base_canon != &base {
            let rest = canonical[base.len()..].to_string();
            format!("{base_canon}{rest}")
        } else {
            canonical.to_string()
        };
        return Some(type_to_template_value(&norm));
    }
    // 2. 数组 → []
    if canonical.trim().ends_with("[]") {
        return Some("[]".to_string());
    }
    // 3. 集合 / 枚举 / Map（模板统一为 [] 或 {}）
    if COLLECTION_TYPES.contains(&base.as_str()) {
        return Some("[]".to_string());
    }
    if MAP_TYPES.contains(&base.as_str()) {
        return Some("{}".to_string());
    }
    // 枚举由 TypeIndex 无法直接判定 is_enum——在字段级通过 has_enum 标记处理。
    // 复杂对象：展开字段。
    let fields = index
        .get(&base)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| !f.is_static)
        .collect::<Vec<_>>();
    if fields.is_empty() {
        return Some("{}".to_string());
    }
    let entries = fields
        .iter()
        .map(|f| {
            let template = resolve_body_json_template(&f.type_text, index, depth + 1)
                .unwrap_or_else(|| "\"…\"".to_string());
            format!("\"{}\":{template}", f.name)
        })
        .collect::<Vec<_>>()
        .join(",");
    Some(format!("{{{entries}}}"))
}

/// 简单类型 JSON 模板占位值（String→""，int→0，double→0.0，boolean→false，UUID→全零）。
fn type_to_template_value(canonical: &str) -> String {
    match canonical {
        "java.lang.String" | "java.lang.Character" | "char" => "\"\"".to_string(),
        "boolean" | "java.lang.Boolean" => "false".to_string(),
        "float" | "double" | "java.lang.Float" | "java.lang.Double" => "0.0".to_string(),
        "long" | "java.lang.Long" | "int" | "java.lang.Integer" | "short" | "java.lang.Short"
        | "byte" | "java.lang.Byte" => "0".to_string(),
        "java.util.UUID" => "\"00000000-0000-0000-0000-000000000000\"".to_string(),
        _ => {
            if canonical.starts_with("java.math.BigDecimal") || canonical.starts_with("java.math.BigInteger") {
                "0".to_string()
            } else {
                "\"…\"".to_string()
            }
        }
    }
}

/// 复杂对象展开的字段名（用于 query 参数展示 / body 字段名）。
fn resolve_complex_object_field_names(canonical: &str, index: &TypeIndex) -> Vec<String> {
    let base = generic_base(canonical);
    if !is_expandable_object_type(&base, false) {
        return Vec::new();
    }
    index
        .get(&base)
        .map(|fields| {
            fields
                .iter()
                .filter(|f| !f.is_static)
                .map(|f| f.name.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// 从注解提取路径列表（value 或 path，value 优先）。
fn get_paths_from_annotation(annotation: &AnnotationDecl) -> Vec<String> {
    for attr in ["value", "path"] {
        let paths = extract_string_array_attribute(annotation, attr);
        if !paths.is_empty() {
            return paths;
        }
    }
    Vec::new()
}

/// 提取字符串数组属性（consumes/produces/value/path；单值或数组）。
fn extract_string_array_attribute(annotation: &AnnotationDecl, attribute_name: &str) -> Vec<String> {
    let Some(v) = annotation.attr(attribute_name) else {
        return Vec::new();
    };
    match v {
        AttrValue::StrArray(items) => items.clone(),
        other => {
            let s = attr_value_to_string(other);
            if s.is_empty() {
                Vec::new()
            } else {
                vec![s]
            }
        }
    }
}

/// 提取注解属性值为字符串（Str 直接取；Enum/Ref 取末段）。
fn attr_value_to_string(v: &AttrValue) -> String {
    match v {
        AttrValue::Str(s) => s.clone(),
        AttrValue::Enum(e) => e.clone(),
        AttrValue::Ref(r) => {
            // `MediaType.APPLICATION_JSON_VALUE` → `application/json`
            let seg = r.rsplit('.').next().unwrap_or(r);
            media_type_const_value(seg).unwrap_or_else(|| seg.to_string())
        }
        AttrValue::StrArray(items) => items.first().cloned().unwrap_or_default(),
        AttrValue::Unknown => String::new(),
    }
}

/// 解析布尔属性值。
fn attr_value_to_bool(v: &AttrValue) -> Option<bool> {
    match v {
        AttrValue::Str(s) => s.parse().ok(),
        _ => None,
    }
}

/// MediaType 常量 → MIME 值（对应原 extractStringValue 对常量的二次解析）。
fn media_type_const_value(seg: &str) -> Option<String> {
    let val = match seg {
        "APPLICATION_JSON_VALUE" => "application/json",
        "APPLICATION_JSON_UTF8_VALUE" => "application/json;charset=UTF-8",
        "APPLICATION_XML_VALUE" => "application/xml",
        "TEXT_PLAIN_VALUE" => "text/plain",
        "TEXT_HTML_VALUE" => "text/html",
        "MULTIPART_FORM_DATA_VALUE" => "multipart/form-data",
        "APPLICATION_FORM_URLENCODED_VALUE" => "application/x-www-form-urlencoded",
        "ALL_VALUE" => "*/*",
        _ => return None,
    };
    Some(val.to_string())
}

/// 提取泛型参数 `List<Long>` → `Long`；无泛型返回 None。
fn generic_param(canonical: &str) -> Option<String> {
    let open = canonical.find('<')?;
    let close = canonical.rfind('>')?;
    if close <= open {
        return None;
    }
    Some(canonical[open + 1..close].to_string())
}

// ========================================================================
//  单测
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::scanner::scan_source;

    fn mk_index() -> TypeIndex {
        let mut idx = TypeIndex::new();
        idx.insert(
            "com.example.api.CreateUserRequest".to_string(),
            vec![
                TypeFieldInfo { name: "name".into(), type_text: "java.lang.String".into(), is_static: false },
                TypeFieldInfo { name: "age".into(), type_text: "java.lang.Integer".into(), is_static: false },
                TypeFieldInfo { name: "status".into(), type_text: "com.example.api.Status".into(), is_static: false },
                TypeFieldInfo { name: "tags".into(), type_text: "java.util.List<java.lang.String>".into(), is_static: false },
            ],
        );
        idx.insert(
            "com.example.api.Status".to_string(),
            vec![TypeFieldInfo { name: "code".into(), type_text: "java.lang.String".into(), is_static: false }],
        );
        idx
    }

    #[test]
    fn assemble_controller_group_basic() {
        let src = r#"
package com.example.api;

import org.springframework.web.bind.annotation.*;
import io.swagger.annotations.Api;
import io.swagger.annotations.ApiOperation;

@Api("用户管理")
@RestController
@RequestMapping("/api/users")
public class UserController {
    private final UserService userService;

    @ApiOperation("用户列表")
    @GetMapping(value = "/list", produces = "application/json")
    public List<User> list(@RequestParam(value = "page", required = false, defaultValue = "1") Integer page) {
        return null;
    }

    @PostMapping("/create")
    public User create(@RequestBody CreateUserRequest req) {
        return null;
    }
}
"#;
        let file = scan_source(src);
        let groups = parse_classes_in_file(&file, "core", &mk_index());
        assert_eq!(groups.len(), 1);
        let group = &groups[0];
        assert_eq!(group.controller_class_name, "UserController");
        assert_eq!(group.controller_qualified_name, "com.example.api.UserController");
        assert_eq!(group.api_tag.as_deref(), Some("用户管理"));
        assert_eq!(group.class_level_path.as_deref(), Some("/api/users"));
        assert_eq!(group.endpoints.len(), 2);

        let list = &group.endpoints[0];
        assert_eq!(list.http_method, HttpMethod::Get);
        assert_eq!(list.full_path, "/api/users/list");
        assert_eq!(list.description.as_deref(), Some("用户列表"));
        assert_eq!(list.parameters.len(), 1);
        assert_eq!(list.parameters[0].name, "page");
        assert_eq!(list.parameters[0].source, ParamSource::Query);
        assert!(!list.parameters[0].required);
        assert_eq!(list.parameters[0].default_value.as_deref(), Some("1"));

        let create = &group.endpoints[1];
        assert_eq!(create.http_method, HttpMethod::Post);
        assert_eq!(create.full_path, "/api/users/create");
        assert_eq!(create.parameters.len(), 1);
        let body = &create.parameters[0];
        assert_eq!(body.source, ParamSource::Body);
        assert!(body.body_json_skeleton.is_some());
        assert!(body.body_json_template.is_some());
    }

    #[test]
    fn body_json_skeleton_and_template() {
        let index = mk_index();
        let skeleton =
            resolve_body_json_skeleton("com.example.api.CreateUserRequest", &index, 0).unwrap();
        assert!(skeleton.contains("\"name\":\"\""));
        assert!(skeleton.contains("\"age\":1"));
        // 嵌套对象 Status → 展开字段
        assert!(skeleton.contains("\"status\":{\"code\":\"\"}"));
        // 集合 → [...]
        assert!(skeleton.contains("\"tags\":[\"\"]"));

        let template =
            resolve_body_json_template("com.example.api.CreateUserRequest", &index, 0).unwrap();
        assert!(template.contains("\"name\":\"\""));
        assert!(template.contains("\"age\":0"));
        assert!(template.contains("\"tags\":[]"));
    }

    #[test]
    fn full_path_variants() {
        assert_eq!(build_full_path("", ""), "/");
        assert_eq!(build_full_path("/api", ""), "/api");
        assert_eq!(build_full_path("", "/list"), "/list");
        assert_eq!(build_full_path("/api", "/list"), "/api/list");
        assert_eq!(build_full_path("/api/", "/list"), "/api/list");
    }

    #[test]
    fn request_mapping_enum_methods_and_array_paths() {
        let src = r#"
package demo;
import org.springframework.web.bind.annotation.*;
@Controller
@RequestMapping({"/sms", "/open/sms"})
public class SmsController {
    @RequestMapping(value = "/send", method = {RequestMethod.POST, RequestMethod.PUT}, consumes = "application/json")
    public void send(@RequestBody String body) {}
}
"#;
        let file = scan_source(src);
        let groups = parse_classes_in_file(&file, "sms", &TypeIndex::new());
        assert_eq!(groups.len(), 1);
        let group = &groups[0];
        // 2 类级路径 × 1 方法路径 × 2 HTTP 方法 = 4
        assert_eq!(group.endpoints.len(), 4);
        let methods: std::collections::HashSet<HttpMethod> =
            group.endpoints.iter().map(|e| e.http_method).collect();
        assert!(methods.contains(&HttpMethod::Post));
        assert!(methods.contains(&HttpMethod::Put));
        // fullPath 覆盖两种前缀
        let paths: std::collections::HashSet<&str> =
            group.endpoints.iter().map(|e| e.full_path.as_str()).collect();
        assert!(paths.contains("/sms/send"));
        assert!(paths.contains("/open/sms/send"));
    }

    #[test]
    fn non_controller_ignored() {
        let src = r#"
package demo;
public class PlainService {
    public void doIt() {}
}
"#;
        let file = scan_source(src);
        assert!(parse_classes_in_file(&file, "core", &TypeIndex::new()).is_empty());
    }
}
