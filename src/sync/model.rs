//! MyHope 服务端数据契约与本地端点模型（1:1 对应旧 IntelliJ 插件 `model/`）。
//!
//! 覆盖两块：
//! - 本地端点模型：`HttpMethod` / `ParamSource` / `EndpointParameter` / `SpringEndpoint` / `ControllerGroup`
//! - MyHope 服务端契约：`MyHopeRequest` 系列、`SnapshotItem`、工作空间/分支/水位/PR/绑定/oplog 结果
//!   （snake_case 序列化，与 myhope-pr-server Zod schema 一致）

use serde::{Deserialize, Deserializer, Serialize};

/// serde helper：字段缺失或值为 `null` 时退化为 [T::default]（服务端快照把空参数组下发为 null，
/// 而 `#[serde(default)]` 只对字段缺失生效）。
pub(crate) fn null_to_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

// ====================================================================
//  本地端点模型（spring/parser.rs 的产出）
// ====================================================================

/// HTTP 方法类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HttpMethod {
    GET,
    POST,
    PUT,
    DELETE,
    PATCH,
    HEAD,
    OPTIONS,
    TRACE,
}

/// 参数来源
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamSource {
    PATH,
    QUERY,
    BODY,
    HEADER,
}

/// 端点参数
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointParameter {
    pub name: String,
    pub r#type: String,
    pub source: ParamSource,
    pub required: bool,
    /// @RequestParam/@PathVariable 的 defaultValue
    pub default_value: Option<String>,
    /// @RequestBody 类型递归解析后的 JSON 骨架展示字符串
    pub body_json_skeleton: Option<String>,
    /// @RequestBody 同步用的 JSON 模板（真实占位值）
    pub body_json_template: Option<String>,
    /// 复杂对象（非 @RequestBody）展开的字段名（点号表示法），用于 query 参数展示
    pub object_fields: Vec<String>,
    /// 参数类型是否为 MultipartFile
    pub is_multipart_file: bool,
}

impl EndpointParameter {
    pub fn new(name: String, r#type: String, source: ParamSource, required: bool) -> Self {
        Self {
            name,
            r#type,
            source,
            required,
            default_value: None,
            body_json_skeleton: None,
            body_json_template: None,
            object_fields: Vec::new(),
            is_multipart_file: false,
        }
    }
}

/// 从 Spring Controller 解析出的端点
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

/// 按 Controller 分组的端点集合
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerGroup {
    pub controller_class_name: String,
    pub controller_qualified_name: String,
    pub class_level_path: Option<String>,
    pub module_name: String,
    pub endpoints: Vec<SpringEndpoint>,
    pub api_tag: Option<String>,
}

/// 端点的内存映射键（仅用于行与状态的对应关系，不持久化）。
/// 必须含 moduleName 与 fullPath：数组路径会产生多条同 path 不同 fullPath 的端点，
/// 同一 Controller 类也可能出现在多个模块，缺任一维度都会撞 key 导致状态串行。
pub fn compute_endpoint_key(endpoint: &SpringEndpoint, group: &ControllerGroup) -> String {
    format!(
        "{}@{}:{}:{}",
        group.controller_qualified_name,
        group.module_name,
        method_str(endpoint.http_method),
        endpoint.full_path
    )
}

pub fn method_str(m: HttpMethod) -> &'static str {
    match m {
        HttpMethod::GET => "GET",
        HttpMethod::POST => "POST",
        HttpMethod::PUT => "PUT",
        HttpMethod::DELETE => "DELETE",
        HttpMethod::PATCH => "PATCH",
        HttpMethod::HEAD => "HEAD",
        HttpMethod::OPTIONS => "OPTIONS",
        HttpMethod::TRACE => "TRACE",
    }
}

/// 根据参数类型名返回 HTTP 请求中合理的占位值（字符串形式）。
/// 用于路径变量、query param 等场景。
pub fn placeholder_value_for_type(r#type: &str) -> String {
    const INTEGRAL: &[&str] = &[
        "int",
        "Integer",
        "java.lang.Integer",
        "long",
        "Long",
        "java.lang.Long",
        "short",
        "Short",
        "java.lang.Short",
        "byte",
        "Byte",
        "java.lang.Byte",
    ];
    const FLOATING: &[&str] = &[
        "double",
        "Double",
        "java.lang.Double",
        "float",
        "Float",
        "java.lang.Float",
    ];
    if INTEGRAL.contains(&r#type) {
        "0".into()
    } else if FLOATING.contains(&r#type) {
        "0.0".into()
    } else if matches!(r#type, "boolean" | "Boolean" | "java.lang.Boolean") {
        "true".into()
    } else if r#type == "java.util.UUID" {
        "00000000-0000-0000-0000-000000000000".into()
    } else {
        ""
            .to_string()
    }
}

// ====================================================================
//  MyHope 请求数据结构（兼容 myhope 服务端 Zod schema）
// ====================================================================

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MyHopeRequest {
    #[serde(default = "default_v")]
    pub v: String,
    pub name: String,
    pub method: String,
    pub endpoint: String,
    #[serde(default)]
    pub params: Vec<MyHopeParam>,
    #[serde(default)]
    pub headers: Vec<MyHopeHeader>,
    #[serde(default)]
    pub body: MyHopeBody,
    #[serde(default)]
    pub auth: MyHopeAuth,
    #[serde(default)]
    pub pre_request_script: String,
    #[serde(default)]
    pub test_script: String,
    #[serde(default)]
    pub request_variables: Vec<MyHopeVariable>,
    #[serde(default)]
    pub responses: serde_json::Map<String, serde_json::Value>,
}

impl Default for MyHopeRequest {
    fn default() -> Self {
        Self {
            v: "17".into(),
            name: String::new(),
            method: String::new(),
            endpoint: String::new(),
            params: Vec::new(),
            headers: Vec::new(),
            body: MyHopeBody::default(),
            auth: MyHopeAuth::default(),
            pre_request_script: String::new(),
            test_script: String::new(),
            request_variables: Vec::new(),
            responses: serde_json::Map::new(),
        }
    }
}

fn default_v() -> String {
    "17".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MyHopeParam {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "default_true")]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MyHopeHeader {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default = "default_true")]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MyHopeBody {
    #[serde(rename = "contentType")]
    pub content_type: Option<String>,
    pub body: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MyHopeAuth {
    #[serde(rename = "authType")]
    pub auth_type: String,
    #[serde(rename = "authActive")]
    pub auth_active: bool,
}

impl Default for MyHopeAuth {
    fn default() -> Self {
        Self {
            auth_type: "inherit".into(),
            auth_active: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MyHopeVariable {
    pub key: String,
    #[serde(default)]
    pub value: String,
}

// ====================================================================
//  端点同步状态
// ====================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStatus {
    /// 未同步到服务端
    UNSYNCED,
    /// 已同步，本地内容与上次同步时一致
    SYNCED,
    /// 已覆盖更新（本地代码在同步后发生过修改）
    MODIFIED,
}

/// 同步结果
#[derive(Debug, Clone, Default)]
pub struct SyncResult {
    pub total: usize,
    pub success: usize,
    pub failed: usize,
    pub collections_created: usize,
    pub requests_created: usize,
    pub requests_skipped: usize,
    pub requests_updated: usize,
    pub requests_merged: usize,
    pub errors: Vec<String>,
    pub pr_created: bool,
    pub pr_message: Option<String>,
}

impl SyncResult {
    /// 同步是否真正成功。
    ///
    /// 必须同时看 [errors]：早退路径（未配置 Token / 取水位失败 / 取快照失败）用
    /// `failed = totalEndpoints` 计数，当选中端点为 0 时该值为 0，只看 failed 会误判成功。
    pub fn is_success(&self) -> bool {
        self.failed == 0 && self.errors.is_empty()
    }
}

// ====================================================================
//  MyHope 服务端数据契约（面向 myhope-pr-server）
// ====================================================================

/// 快照条目类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemType {
    #[serde(rename = "collection")]
    COLLECTION,
    #[serde(rename = "request")]
    REQUEST,
}

impl ItemType {
    pub fn as_str(&self) -> &'static str {
        match self {
            ItemType::COLLECTION => "collection",
            ItemType::REQUEST => "request",
        }
    }
}

/// 快照 items 元素（对应 myhope 服务端数据结构规范 §1.1）。
///
/// JSON 字段名使用 snake_case（parent_id / pre_request_script / test_script / request_variables）。
/// 注意：快照 GET 的 data 是 items 数组（无外壳），元素即此结构。
/// 写入只走增量 push_oplog（op payload 不含 id/parent_id/type/prev_entity_id/next_entity_id 等保留字段）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SnapshotItem {
    pub id: String,
    #[serde(rename = "parent_id", skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub r#type: ItemType,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default, deserialize_with = "null_to_default", skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<MyHopeParam>,
    #[serde(default, deserialize_with = "null_to_default", skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<MyHopeHeader>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<MyHopeAuth>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<MyHopeBody>,
    #[serde(rename = "pre_request_script", skip_serializing_if = "Option::is_none")]
    pub pre_request_script: Option<String>,
    #[serde(rename = "test_script", skip_serializing_if = "Option::is_none")]
    pub test_script: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "request_variables", default, deserialize_with = "null_to_default", skip_serializing_if = "Vec::is_empty")]
    pub request_variables: Vec<MyHopeVariable>,
}

impl SnapshotItem {
    pub fn collection(id: String, parent_id: Option<String>, title: String, description: Option<String>) -> Self {
        Self {
            id,
            parent_id,
            r#type: ItemType::COLLECTION,
            title,
            method: None,
            endpoint: None,
            params: Vec::new(),
            headers: Vec::new(),
            auth: None,
            body: None,
            pre_request_script: None,
            test_script: None,
            description,
            request_variables: Vec::new(),
        }
    }

    pub fn request(
        id: String,
        parent_id: Option<String>,
        title: String,
        method: String,
        endpoint: String,
        params: Vec<MyHopeParam>,
        headers: Vec<MyHopeHeader>,
        auth: Option<MyHopeAuth>,
        body: Option<MyHopeBody>,
        description: Option<String>,
    ) -> Self {
        Self {
            id,
            parent_id,
            r#type: ItemType::REQUEST,
            title,
            method: Some(method),
            endpoint: Some(endpoint),
            params,
            headers,
            auth,
            body,
            pre_request_script: None,
            test_script: None,
            description,
            request_variables: Vec::new(),
        }
    }
}

/// 工作区信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(rename = "is_default", default)]
    pub is_default: bool,
}

/// 分支信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BranchInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    #[serde(rename = "is_primary", default)]
    pub is_primary: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "head_commit_version", default, skip_serializing_if = "Option::is_none")]
    pub head_commit_version: Option<i32>,
}

/// GET /branches/oplog/head 响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OplogHeadInfo {
    #[serde(rename = "branch_id")]
    pub branch_id: String,
    #[serde(rename = "workspace_id")]
    pub workspace_id: String,
    #[serde(rename = "current_seq")]
    pub current_seq: u32,
    #[serde(rename = "head_commit_version")]
    pub head_commit_version: u32,
    #[serde(rename = "head_tree_hash")]
    pub head_tree_hash: Option<String>,
}

/// GET /protection-rules/by-branch 响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProtectionInfo {
    #[serde(rename = "branch_id")]
    pub branch_id: String,
    #[serde(rename = "is_protected", default)]
    pub is_protected: bool,
    #[serde(rename = "require_approvals", default = "default_u32_1")]
    pub require_approvals: u32,
    #[serde(rename = "require_approval_from", default = "default_str_any")]
    pub require_approval_from: String,
    #[serde(rename = "allow_admin_bypass", default = "default_true")]
    pub allow_admin_bypass: bool,
    #[serde(rename = "dismiss_stale_approvals", default)]
    pub dismiss_stale_approvals: bool,
    #[serde(rename = "allow_self_approval", default)]
    pub allow_self_approval: bool,
    #[serde(rename = "allow_auto_merge", default = "default_true")]
    pub allow_auto_merge: bool,
}

fn default_true() -> bool {
    true
}

fn default_u32_1() -> u32 {
    1
}

fn default_str_any() -> String {
    "any".into()
}

/// Pull Request 信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullRequestInfo {
    pub id: String,
    #[serde(rename = "access_instance_id", skip_serializing_if = "Option::is_none")]
    pub access_instance_id: Option<String>,
    #[serde(rename = "user_app_id", skip_serializing_if = "Option::is_none")]
    pub user_app_id: Option<String>,
    #[serde(rename = "branch_id", skip_serializing_if = "Option::is_none")]
    pub branch_id: Option<String>,
    #[serde(rename = "workspace_id", skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    #[serde(rename = "source_branch_id", skip_serializing_if = "Option::is_none")]
    pub source_branch_id: Option<String>,
    #[serde(rename = "target_branch_id", skip_serializing_if = "Option::is_none")]
    pub target_branch_id: Option<String>,
    #[serde(rename = "source_branch_name", skip_serializing_if = "Option::is_none")]
    pub source_branch_name: Option<String>,
    #[serde(rename = "target_branch_name", skip_serializing_if = "Option::is_none")]
    pub target_branch_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(rename = "merge_status", skip_serializing_if = "Option::is_none")]
    pub merge_status: Option<String>,
    #[serde(rename = "created_at", skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
}

impl PullRequestInfo {
    /// 是否"进行中"（未 merged / closed）
    pub fn is_in_progress(&self) -> bool {
        self.status != "merged" && self.status != "closed"
    }
}

/// GET /pull-requests 列表响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PullRequestListResult {
    #[serde(default)]
    pub items: Vec<PullRequestInfo>,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub page: u32,
    #[serde(rename = "per_page", default = "default_u32_20")]
    pub per_page: u32,
    #[serde(rename = "total_pages", default = "default_u32_1")]
    pub total_pages: u32,
}

impl Default for PullRequestListResult {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            total: 0,
            page: 1,
            per_page: 20,
            total_pages: 1,
        }
    }
}

fn default_u32_20() -> u32 {
    20
}

/// PUT /bind-myhope 响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BindingInfo {
    pub ok: bool,
    #[serde(rename = "access_instance_id")]
    pub access_instance_id: Option<String>,
    #[serde(rename = "user_app_id")]
    pub user_app_id: Option<String>,
}

/// GET /auth/token-info 中的 myhope_binding 对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MyHopeBinding {
    #[serde(rename = "myhope_instance_id")]
    pub instance_id: Option<String>,
    #[serde(rename = "myhope_user_id")]
    pub user_id: Option<String>,
    #[serde(rename = "myhope_user_name")]
    pub user_name: Option<String>,
}

/// GET /auth/token-info 响应——字段以后端返回为准。
///
/// 注意：服务端**不下发** `valid` 字段，缺失时恒为 false；绑定有效性以 **HTTP 200** 判断。
/// 请勿使用 [valid] 作为有效性依据。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenInfo {
    /// 服务端实际不下发该字段，缺失时恒为 false；绑定有效性以 HTTP 200 判断。
    #[serde(default)]
    pub valid: bool,
    #[serde(rename = "access_instance_id")]
    pub access_instance_id: Option<String>,
    #[serde(rename = "user_app_id")]
    pub user_app_id: Option<String>,
    #[serde(rename = "myhope_binding")]
    pub myhope_binding: Option<MyHopeBinding>,
    #[serde(rename = "expires_at")]
    pub expires_at: Option<String>,
}

/// push_oplog 响应 / 409 冲突解析
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OplogPushResult {
    pub accepted: bool,
    #[serde(rename = "server_max_seq")]
    pub server_max_seq: Option<u32>,
    #[serde(rename = "commit_version")]
    pub commit_version: Option<u32>,
    pub reason: Option<String>,
}

// ====================================================================
//  确定性实体 id 生成（local-first，跨扫描稳定）
// ====================================================================

use sha2::{Digest, Sha256};

/// 确定性实体 id 生成（SHA-256 前 12 hex，带前缀）。
/// 集合用 `hc_` + controllerQualifiedName 的 hash；请求用 `hr_` + "HTTP_METHOD:fullPath" 的 hash。
pub fn generate_entity_id(prefix: &str, key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}_{hex}")
}

// ====================================================================
//  单测
// ====================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_values() {
        assert_eq!(placeholder_value_for_type("Integer"), "0");
        assert_eq!(placeholder_value_for_type("double"), "0.0");
        assert_eq!(placeholder_value_for_type("Boolean"), "true");
        assert_eq!(placeholder_value_for_type("java.util.UUID"), "00000000-0000-0000-0000-000000000000");
        assert_eq!(placeholder_value_for_type("java.lang.String"), "");
    }

    #[test]
    fn entity_id_is_deterministic_and_scoped() {
        let a = generate_entity_id("hc", "com.example.UserController");
        let b = generate_entity_id("hc", "com.example.UserController");
        assert_eq!(a, b);
        assert!(a.starts_with("hc_"));
        assert_eq!(a.len(), 3 + 12);

        // 目标目录后缀保证跨目录唯一
        let root = generate_entity_id("hc", "com.example.UserController@root");
        let dir = generate_entity_id("hc", "com.example.UserController@ws_col_abc");
        assert_ne!(root, dir);
    }

    #[test]
    fn endpoint_key_has_all_dimensions() {
        let group = ControllerGroup {
            controller_class_name: "UserController".into(),
            controller_qualified_name: "com.example.UserController".into(),
            class_level_path: Some("/api".into()),
            module_name: "web".into(),
            endpoints: vec![],
            api_tag: None,
        };
        let ep = SpringEndpoint {
            controller_class_name: "UserController".into(),
            controller_class_qualified_name: "com.example.UserController".into(),
            method_name: "list".into(),
            http_method: HttpMethod::GET,
            path: "/users".into(),
            full_path: "/api/users".into(),
            description: None,
            parameters: vec![],
            consumes: vec![],
        };
        assert_eq!(
            compute_endpoint_key(&ep, &group),
            "com.example.UserController@web:GET:/api/users"
        );
    }

    #[test]
    fn myhope_request_serializes_camel_case_with_v17() {
        let req = MyHopeRequest {
            name: "Get Users".into(),
            method: "GET".into(),
            endpoint: "/api/users".into(),
            ..Default::default()
        };
        let json = serde_json::to_value(&req).unwrap();
        assert_eq!(json["v"], "17");
        assert_eq!(json["method"], "GET");
        assert_eq!(json["responses"].as_object().unwrap().len(), 0);
    }

    #[test]
    fn token_info_parses_without_valid_field() {
        // 真实服务端（本地调试实例）返回：无 valid 字段 + 额外展示字段，都能容错解析
        let raw = r#"{"access_instance_id":"acc_c94322c721c8","access_instance_name":"演示接入实例","created_at":"2026-12-29T06:05:17.862421Z","email":"abc@163.com","expires_at":"2027-12-29T06:05:17.862421Z","last_used_at":"2026-12-29T06:18:09.941348Z","myhope_binding":{"myhope_instance_id":"mh_x","myhope_user_id":"idea_y","myhope_user_name":"Tester"},"permanent":false,"remaining_days":364,"token_id":"api-tok_x","token_name":"演示"}"#;
        let info: TokenInfo = serde_json::from_str(raw).unwrap();
        assert!(!info.valid); // 缺失 → 恒 false（业务以 HTTP 200 判断，勿用此字段）
        assert_eq!(info.access_instance_id.as_deref(), Some("acc_c94322c721c8"));
        assert_eq!(info.expires_at.as_deref(), Some("2027-12-29T06:05:17.862421Z"));
        let binding = info.myhope_binding.unwrap();
        assert_eq!(binding.instance_id.as_deref(), Some("mh_x"));
        assert_eq!(binding.user_id.as_deref(), Some("idea_y"));
    }

    #[test]
    fn snapshot_item_uses_snake_case() {
        let item = SnapshotItem::request(
            "hr_abc".into(),
            Some("hc_def".into()),
            "Get Users".into(),
            "GET".into(),
            "/api/users".into(),
            vec![],
            vec![],
            None,
            None,
            None,
        );
        let json = serde_json::to_value(&item).unwrap();
        assert_eq!(json["id"], "hr_abc");
        assert_eq!(json["parent_id"], "hc_def");
        assert_eq!(json["type"], "request");
        assert_eq!(json["method"], "GET");
        // 空的列表被 skip，不参与内容对比
        assert!(json.get("params").is_none());
    }
}
