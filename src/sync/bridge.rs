//! `spring::parser` 视图类型 → `sync::model` 同步模型 的桥接层。
//!
//! 背景：原 Kotlin 插件只有一份端点 model（`model/SpringEndpoint.kt`），移植时
//! `spring::parser`（扫描/解析层）与 `sync::model`（同步模型）各自维护了一套同名类型
//! （HttpMethod/ParamSource/EndpointParameter/SpringEndpoint/ControllerGroup），字段同构。
//! 本模块提供集中映射，供命令层/同步动作把扫描结果送入 [super::service::SyncService]。
//!
//! 两边差异仅在命名风格（model 用全大写枚举）与 `parser::EndpointParameter.description`
//! （展示辅助字段，model 不需要，映射时丢弃）。

use crate::spring::parser::{self};
use crate::sync::model::{
    self, ControllerGroup, EndpointParameter, HttpMethod, SpringEndpoint,
};

/// 映射 HTTP 方法。
pub fn http_method(m: parser::HttpMethod) -> HttpMethod {
    match m {
        parser::HttpMethod::Get => HttpMethod::GET,
        parser::HttpMethod::Post => HttpMethod::POST,
        parser::HttpMethod::Put => HttpMethod::PUT,
        parser::HttpMethod::Delete => HttpMethod::DELETE,
        parser::HttpMethod::Patch => HttpMethod::PATCH,
        parser::HttpMethod::Head => HttpMethod::HEAD,
        parser::HttpMethod::Options => HttpMethod::OPTIONS,
        parser::HttpMethod::Trace => HttpMethod::TRACE,
    }
}

/// 映射参数来源。
pub fn param_source(s: parser::ParamSource) -> model::ParamSource {
    match s {
        parser::ParamSource::Path => model::ParamSource::PATH,
        parser::ParamSource::Query => model::ParamSource::QUERY,
        parser::ParamSource::Body => model::ParamSource::BODY,
        parser::ParamSource::Header => model::ParamSource::HEADER,
    }
}

/// 映射单个端点参数（丢弃 parser 独有的展示 `description`）。
pub fn endpoint_parameter(p: &parser::EndpointParameter) -> EndpointParameter {
    EndpointParameter {
        name: p.name.clone(),
        r#type: p.r#type.clone(),
        source: param_source(p.source),
        required: p.required,
        default_value: p.default_value.clone(),
        body_json_skeleton: p.body_json_skeleton.clone(),
        body_json_template: p.body_json_template.clone(),
        object_fields: p.object_fields.clone(),
        is_multipart_file: p.is_multipart_file,
    }
}

/// 映射单个端点。
pub fn spring_endpoint(e: &parser::SpringEndpoint) -> SpringEndpoint {
    SpringEndpoint {
        controller_class_name: e.controller_class_name.clone(),
        controller_class_qualified_name: e.controller_class_qualified_name.clone(),
        method_name: e.method_name.clone(),
        http_method: http_method(e.http_method),
        path: e.path.clone(),
        full_path: e.full_path.clone(),
        description: e.description.clone(),
        parameters: e.parameters.iter().map(endpoint_parameter).collect(),
        consumes: e.consumes.clone(),
    }
}

/// 映射按 Controller 分组的端点集合。
pub fn controller_group(g: &parser::ControllerGroup) -> ControllerGroup {
    ControllerGroup {
        controller_class_name: g.controller_class_name.clone(),
        controller_qualified_name: g.controller_qualified_name.clone(),
        class_level_path: g.class_level_path.clone(),
        module_name: g.module_name.clone(),
        endpoints: g.endpoints.iter().map(spring_endpoint).collect(),
        api_tag: g.api_tag.clone(),
    }
}

/// 批量映射分组（供同步动作把扫描结果整批送入同步服务）。
pub fn controller_groups(groups: &[parser::ControllerGroup]) -> Vec<ControllerGroup> {
    groups.iter().map(controller_group).collect()
}

/// 从扫描分组中按「内存端点键」筛选出选中的端点，保留其分组结构。
///
/// 返回的新分组**只含被选中的端点**（未选中的组被跳过）。用于「同步选中」动作：
/// 表格勾选的 key 集合 → 子集分组 → 送入同步服务（与全量同步共用同一链路）。
pub fn filter_groups_by_keys<'a>(
    groups: &'a [parser::ControllerGroup],
    keys: &std::collections::BTreeSet<String>,
) -> Vec<parser::ControllerGroup> {
    // 与面板行 / model::compute_endpoint_key 同一格式：controller@module:METHOD:path
    let key = |g: &parser::ControllerGroup, e: &parser::SpringEndpoint| {
        format!(
            "{}@{}:{}:{}",
            g.controller_qualified_name, g.module_name, e.http_method.as_str(), e.full_path
        )
    };
    let mut result: Vec<parser::ControllerGroup> = Vec::new();
    for group in groups {
        let kept: Vec<parser::SpringEndpoint> = group
            .endpoints
            .iter()
            .filter(|e| keys.contains(&key(group, e)))
            .cloned()
            .collect();
        if !kept.is_empty() {
            let mut g = group.clone();
            g.endpoints = kept;
            result.push(g);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spring::parser::{self};
    use crate::spring::scanner::scan_source;

    const SAMPLE: &str = r#"
package com.example.demo;
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api")
public class DemoController {
    @GetMapping("/{id}")
    public String get(@PathVariable Long id) { return null; }
    @PostMapping("/save")
    public String save(@RequestBody Body b) { return null; }
}
"#;

    fn parse_groups() -> Vec<parser::ControllerGroup> {
        let file = scan_source(SAMPLE);
        let index = parser::TypeIndex::default();
        file.classes
            .iter()
            .filter(|c| parser::is_spring_controller(c))
            .filter_map(|c| parser::parse_controller_class(c, &file, "demo-web", &index))
            .collect()
    }

    #[test]
    fn maps_all_fields_and_enum_variants() {
        let groups = parse_groups();
        assert_eq!(groups.len(), 1);
        let mapped = controller_group(&groups[0]);
        assert_eq!(mapped.controller_qualified_name, "com.example.demo.DemoController");
        assert_eq!(mapped.module_name, "demo-web");
        assert_eq!(mapped.endpoints.len(), 2);
        assert_eq!(mapped.endpoints[0].http_method, HttpMethod::GET);
        assert_eq!(mapped.endpoints[1].http_method, HttpMethod::POST);
        assert_eq!(mapped.endpoints[0].full_path, "/api/{id}");
        let param = &mapped.endpoints[0].parameters[0];
        assert_eq!(param.name, "id");
        assert_eq!(param.source, model::ParamSource::PATH);
    }

    #[test]
    fn batch_maps_all_groups() {
        let groups = parse_groups();
        let mapped = controller_groups(&groups);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].endpoints.len(), 2);
    }

    #[test]
    fn filter_keeps_only_checked_endpoints_and_groups() {
        let groups = parse_groups();
        let keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        // 勾选第二个端点（POST /api/save）
        let checked: std::collections::BTreeSet<String> = groups
            .iter()
            .flat_map(|g| {
                g.endpoints
                    .iter()
                    .filter(|e| e.http_method == parser::HttpMethod::Post)
                    .map(|e| {
                        format!(
                            "{}@{}:{}:{}",
                            g.controller_qualified_name, g.module_name, e.http_method.as_str(), e.full_path
                        )
                    })
            })
            .collect();
        assert!(!checked.is_empty());
        let filtered = filter_groups_by_keys(&groups, &checked);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].endpoints.len(), 1);
        assert_eq!(filtered[0].endpoints[0].http_method, parser::HttpMethod::Post);
        let _ = keys;
    }

    #[test]
    fn empty_keys_yield_no_groups() {
        let groups = parse_groups();
        let filtered = filter_groups_by_keys(&groups, &std::collections::BTreeSet::new());
        assert!(filtered.is_empty());
    }
}
