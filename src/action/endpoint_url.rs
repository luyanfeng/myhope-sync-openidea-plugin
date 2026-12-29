//! 编辑上下文 Copy 动作的纯逻辑层（对应 `action/EndpointUrlAction.kt` 系列）。
//!
//! 与 IDE 解耦：给定「光标所在 Spring 方法所在类源码 + 同文件解析环境 + 项目 resources
//! 各文件内容」，产出四种复制文本：完整 URL（含查询串）、path、curl、JSON 模板。
//! 端口解析为纯文本函数（properties/YAML 简单按行解析），与旧插件一致。

use crate::spring::parser::{ControllerGroup, HttpMethod, ParamSource, SpringEndpoint, TypeIndex, parse_controller_class};
use crate::spring::scanner::{ClassDecl, scan_source};

const DEFAULT_HOST: &str = "127.0.0.1";
const DEFAULT_PORT: u16 = 8080;

/// 单个查询参数信息。
#[derive(Debug, Clone, PartialEq)]
pub struct QueryParam {
    pub name: String,
    pub r#type: String,
    pub required: bool,
    pub default_value: Option<String>,
}

/// 从方法上提取出的端点信息。
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointInfo {
    pub full_path: String,
    pub http_method: HttpMethod,
    pub path_variables: Vec<(String, String)>,
    pub query_params: Vec<QueryParam>,
    /// @RequestBody 的 JSON 模板（真实占位值）
    pub body_templates: Vec<String>,
    /// @RequestHeader 的 (header 名, 默认值/占位)
    pub headers: Vec<(String, String)>,
}

impl EndpointInfo {
    pub fn has_request_body(&self) -> bool {
        !self.body_templates.is_empty()
    }
}

/// 从类源码 + 方法名提取端点信息（单个方法多个映射注解时取第一个匹配端点）。
pub fn extract_endpoint_info(
    source: &str,
    method_name: &str,
    module_or_empty: &str,
    index: &TypeIndex,
) -> Option<EndpointInfo> {
    let file = scan_source(source);
    let cls = file
        .classes
        .iter()
        .find(|c| is_spring_controller(c) && c.methods.iter().any(|m| m.name == method_name))?;
    let group = parse_controller_class(cls, &file, module_or_empty, index)?;
    let endpoint = group
        .endpoints
        .iter()
        .find(|e| e.method_name == method_name)?
        .clone();
    Some(endpoint_to_info(&group, &endpoint))
}

fn is_spring_controller(cls: &ClassDecl) -> bool {
    crate::spring::parser::is_spring_controller(cls)
}

fn endpoint_to_info(_group: &ControllerGroup, endpoint: &SpringEndpoint) -> EndpointInfo {
    EndpointInfo {
        full_path: endpoint.full_path.clone(),
        http_method: endpoint.http_method,
        path_variables: endpoint
            .parameters
            .iter()
            .filter(|p| p.source == ParamSource::Path)
            .map(|p| (p.name.clone(), p.name.clone()))
            .collect(),
        query_params: endpoint
            .parameters
            .iter()
            .filter(|p| p.source == ParamSource::Query)
            .map(|q| QueryParam {
                name: q.name.clone(),
                r#type: q.r#type.clone(),
                required: q.required,
                default_value: q.default_value.clone(),
            })
            .collect(),
        body_templates: endpoint
            .parameters
            .iter()
            .filter(|p| p.source == ParamSource::Body)
            .filter_map(|p| p.body_json_template.clone())
            .collect(),
        headers: endpoint
            .parameters
            .iter()
            .filter(|p| p.source == ParamSource::Header)
            .map(|h| (h.name.clone(), h.default_value.clone().unwrap_or_default()))
            .collect(),
    }
}

/// 生成查询串（含开头 `?`）：required=false 跳过；有默认值 → name=value；
/// 否则 → name={name} 占位。
pub fn append_query_params(query_params: &[QueryParam]) -> String {
    let mut parts = Vec::new();
    for param in query_params {
        if !param.required {
            continue;
        }
        let value = param.default_value.clone().unwrap_or_else(|| format!("{{{}}}", param.name));
        parts.push(format!("{}={}", param.name, value));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("?{}", parts.join("&"))
    }
}

/// 构造 curl 命令：有 @RequestBody → `-H 'Content-Type: application/json' -d '<模板>'`；
/// 有 @RequestHeader → 每个 header 追加 `-H 'name: value'`。
pub fn build_curl_command(info: &EndpointInfo, url_with_query: &str) -> String {
    let mut out = format!("curl -X {} '{}'", info.http_method.as_str(), url_with_query);
    if let Some(template) = info.body_templates.first() {
        out.push_str(" -H 'Content-Type: application/json' -d '");
        out.push_str(template);
        out.push('\'');
    }
    for (name, value) in &info.headers {
        out.push_str(" -H '");
        out.push_str(name);
        out.push_str(": ");
        out.push_str(value);
        out.push('\'');
    }
    out
}

/// 四种复制文本（对应 EndpointUrlAction 子类 getOutputText）。
pub enum CopyKind {
    /// 完整 HTTP 地址（含查询串）
    FullUrl,
    /// 仅 path
    Path,
    /// curl 命令
    Curl,
}

/// 组装复制文本。
#[allow(unused_variables)]
pub fn build_copy_text(kind: CopyKind, info: &EndpointInfo, url: &str, url_with_query: &str, curl: &str) -> String {
    match kind {
        CopyKind::FullUrl => url_with_query.to_string(),
        CopyKind::Path => info.full_path.clone(),
        CopyKind::Curl => curl.to_string(),
    }
}

/// 组装完整地址与查询串（供命令处理器拼 URL）。
pub fn build_url(info: &EndpointInfo, port: u16) -> (String, String) {
    let url = format!("http://{DEFAULT_HOST}:{port}{}", info.full_path);
    let url_with_query = format!("{url}{}", append_query_params(&info.query_params));
    (url, url_with_query)
}

// ======================== 端口解析（纯文本） ========================

/// 从 resources 根各文件中解析端口，按优先级 application.yml/yaml/properties；
/// 全部读不到返回 [DEFAULT_PORT]。
pub fn resolve_port_from_files(files: &[(String, String)]) -> u16 {
    let mut yml: Option<String> = None;
    let mut yaml: Option<String> = None;
    let mut properties: Option<String> = None;
    for (name, content) in files {
        match name.as_str() {
            "application.yml" => yml = Some(content.clone()),
            "application.yaml" => yaml = Some(content.clone()),
            "application.properties" => properties = Some(content.clone()),
            _ => {}
        }
    }
    for content in [yml, yaml, properties].into_iter().flatten() {
        if let Some(port) = parse_port_from_content(&content) {
            return port;
        }
    }
    DEFAULT_PORT
}

/// 按内容解析端口：properties 正则、YAML 顶层 server 块。
fn parse_port_from_content(content: &str) -> Option<u16> {
    // 先尝试 YAML（application.yml/yaml）
    if let Some(p) = parse_port_from_yaml(content) {
        return Some(p);
    }
    // .properties
    parse_port_from_properties(content)
}

/// properties 行解析：`server.port = 8080`。
fn parse_port_from_properties(content: &str) -> Option<u16> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            continue;
        }
        // `server.port[=:] 8080`
        if let Some((_, rest)) = trimmed.split_once("server.port") {
            let rest = rest.trim_start_matches(|c: char| c == '=' || c == ':' || c.is_whitespace());
            if let Ok(p) = rest.trim().parse::<u16>() {
                if p > 0 {
                    return Some(p);
                }
            }
        }
    }
    None
}

/// YAML 解析端口：仅顶层 `server:` 块的缩进子级 `port: <数字>`。
fn parse_port_from_yaml(content: &str) -> Option<u16> {
    let mut in_server_block = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let first_char = line.chars().next()?;
        let is_top_level = first_char != ' ' && first_char != '\t';
        if is_top_level {
            in_server_block = trimmed == "server:" || trimmed.starts_with("server:");
            continue;
        }
        if !in_server_block {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("port:") {
            let p = rest.trim().parse::<u16>().ok()?;
            if p > 0 {
                return Some(p);
            }
        }
    }
    None
}

// ======================== Copy to JSON ========================

/// 把光标处 Java 类型递归展开为 JSON 模板（真实占位值），对应 `resolveJsonTemplate`。
pub fn copy_class_to_json(
    source: &str,
    param_type: &str,
    index: &TypeIndex,
) -> Option<String> {
    let file = scan_source(source);
    let canonical = file.resolve_type(param_type);
    crate::spring::parser::resolve_body_json_template(&canonical, index, 0)
}

// ========================================================================
//  单测
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_index() -> TypeIndex {
        let mut idx = TypeIndex::new();
        idx.insert(
            "com.example.api.CreateUserRequest".to_string(),
            vec![
                crate::spring::parser::TypeFieldInfo {
                    name: "name".into(),
                    type_text: "java.lang.String".into(),
                    is_static: false,
                },
                crate::spring::parser::TypeFieldInfo {
                    name: "age".into(),
                    type_text: "java.lang.Integer".into(),
                    is_static: false,
                },
            ],
        );
        idx
    }

    const SRC: &str = r#"
package com.example.api;
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api/users")
public class UserController {
    @GetMapping("/{id}")
    public User get(@PathVariable("id") Long id, @RequestParam(value = "page", required = false) Integer page) {
        return null;
    }
    @PostMapping
    public User create(@RequestBody CreateUserRequest req, @RequestHeader("X-Token") String token) {
        return null;
    }
}
"#;

    #[test]
    fn extract_endpoint_picks_by_method_name() {
        let index = sample_index();
        let info = extract_endpoint_info(SRC, "get", "core", &index).unwrap();
        assert_eq!(info.full_path, "/api/users/{id}");
        assert_eq!(info.http_method, HttpMethod::Get);
        assert_eq!(info.path_variables.len(), 1);
        assert_eq!(info.query_params.len(), 1);
        assert!(!info.query_params[0].required);
    }

    #[test]
    fn query_string_and_curl() {
        let index = sample_index();
        let info = extract_endpoint_info(SRC, "create", "core", &index).unwrap();
        assert_eq!(info.http_method, HttpMethod::Post);
        assert!(info.query_params.is_empty()); // create 无 query 参数
        assert_eq!(info.body_templates.len(), 1);
        assert_eq!(info.headers.len(), 1);
        let (url, url_with_query) = build_url(&info, 8080);
        assert_eq!(url, "http://127.0.0.1:8080/api/users");
        let curl = build_curl_command(&info, &url_with_query);
        assert!(curl.contains("-X POST"));
        assert!(curl.contains("Content-Type: application/json"));
        // 旧插件对 @RequestHeader 复制参数名作 header 名（1:1 保持）
        assert!(curl.contains("token: "));
    }

    #[test]
    fn copy_text_kinds() {
        let index = sample_index();
        let info = extract_endpoint_info(SRC, "get", "core", &index).unwrap();
        let (url, url_with_query) = build_url(&info, 8080);
        let curl = build_curl_command(&info, &url_with_query);
        assert_eq!(build_copy_text(CopyKind::Path, &info, &url, &url_with_query, &curl), "/api/users/{id}");
        assert_eq!(build_copy_text(CopyKind::FullUrl, &info, &url, &url_with_query, &curl), url_with_query);
        assert_eq!(build_copy_text(CopyKind::Curl, &info, &url, &url_with_query, &curl), curl);
    }

    #[test]
    fn port_from_resources() {
        assert_eq!(resolve_port_from_files(&[]), 8080);
        assert_eq!(
            resolve_port_from_files(&[("application.properties".into(), "server.port=18080\n".into())]),
            18080
        );
        assert_eq!(
            resolve_port_from_files(&[("application.yml".into(), "server:\n  port: 9090\n".into())]),
            9090
        );
        // management.server 的 port 不应误命中
        assert_eq!(
            resolve_port_from_files(&[("application.yml".into(), "management:\n  server:\n    port: 9999\n".into())]),
            8080
        );
        // yml 优先于 properties
        assert_eq!(
            resolve_port_from_files(&[
                ("application.yml".into(), "server:\n  port: 7070\n".into()),
                ("application.properties".into(), "server.port=18080\n".into()),
            ]),
            7070
        );
    }
}
