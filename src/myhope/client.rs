//! MyHope REST API 客户端（面向 myhope-pr-server），1:1 对应旧插件 `myhope/MyHopeClient.kt`。
//!
//! 认证：第三方客户端走 `/pr-api/` 前缀，必需两个 header：
//! - `X-API-Token: <api-tok_xxx>`（Owner 分发的接入 token）
//! - `X-MyHope-Instance-ID: <mh_xxx>`（客户端本地生成并持久化，每实例唯一）
//!
//! 三层隔离：
//! - `access_instance_id`（服务端生成 acc_xxx）
//! - `user_app_id`（服务端生成 app_xxx，绑定后返回）
//! - `workspace_id`（客户端本地生成 ws_xxx）
//! POST body 传、GET query 传。
//!
//! HTTP 传输经注入式 [HttpTransport] 解耦：真机默认 [host_transport]（调
//! OpenIDEA SDK `host::net::fetch`，capability `net.http:setting:serverUrl` /
//! `net:setting:serverUrl`），测试注入 mock 传输即可整链路单测协议。

use std::collections::BTreeMap;

use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use openidea_plugin::host;
use openidea_plugin::{HttpRequest, HttpResponse};

use crate::sync::model::{
    BindingInfo, BranchInfo, OplogHeadInfo, OplogPushResult, ProtectionInfo, PullRequestInfo,
    PullRequestListResult, SnapshotItem, TokenInfo, WorkspaceInfo,
};

/// Java `URLEncoder` 语义的 URL 编码集合：保留 `.` `-` `_` `*`，其余 ASCII 可打印字符编码；
/// 空格经 [urlencode] 单独转 `+`（与旧插件行为一致）。
const URLENCODE_SET: &AsciiSet = &CONTROLS
    .add(b'!')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}')
    .add(b'~');

/// `URLEncoder.encode(key, "UTF-8")` 的移植（空格→`+`，非 ASCII 按 UTF-8 百分号编码）。
fn urlencode(s: &str) -> String {
    utf8_percent_encode(s, URLENCODE_SET)
        .collect::<String>()
        .replace(' ', "+")
}

/// 客户端日志：wasm（生产）走 SDK `host::log`；native（cargo test）为 no-op，
/// 避免依赖 mock host 安装。
/// 日志：wasm（生产）→ host::log；native（cargo test）→ no-op。
/// native 下参数不使用，加 allow 避免无条件警告。
/// 按设置页 `logLevel` 过滤：仅当设置为 DEBUG/INFO（默认）时输出 INFO 级日志，
/// WARN/ERROR 设置下抑制，避免把同步细节刷进 IN 日志。
#[allow(unused_variables)]
pub fn log_info(message: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        let level = crate::settings::log_level();
        if level == "DEBUG" || level == "INFO" {
            openidea_plugin::host::log(openidea_plugin::LogLevel::Info, message);
        }
    }
}

/// MyHope API 调用异常（对应旧 `MyHopeException`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyHopeError {
    pub message: String,
}

impl MyHopeError {
    fn new(message: impl Into<String>) -> Self {
        Self { message: message.into() }
    }
}

impl std::fmt::Display for MyHopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for MyHopeError {}

/// MyHope 客户端方法结果。
pub type Result<T> = std::result::Result<T, MyHopeError>;

/// HTTP 传输抽象：入参 [HttpRequest]，出参 [HttpResponse]。
/// 真机走 SDK host，测试注入 mock，双方都不触网。
pub type HttpTransport = Box<dyn Fn(&HttpRequest) -> std::result::Result<HttpResponse, String>>;

/// 默认传输：调 OpenIDEA SDK `host::fetch`（v0.1.62 顶层函数）。
pub fn host_transport() -> HttpTransport {
    Box::new(|req: &HttpRequest| host::fetch(req).map_err(|e| format!("{e:?}")))
}

/// MyHope REST API 客户端。
pub struct MyHopeClient {
    server_url: String,
    api_token: String,
    instance_id: String,
    myhope_user_id: String,
    myhope_user_name: String,
    transport: HttpTransport,

    /// 绑定后的 myhope_user_id（bind 成功后写入）。
    pub current_user_id: Option<String>,
    /// 绑定后服务端返回的 access_instance_id / user_app_id 缓存。
    pub bound_access_instance_id: Option<String>,
    pub bound_user_app_id: Option<String>,
}

impl MyHopeClient {
    /// 构造客户端。`server_url` 允许带尾部 `/`（内部统一去除）。
    /// `myhope_user_id` / `myhope_user_name` 用于首次 bind（可后续 `with_identity` 补齐）。
    pub fn new(server_url: &str, api_token: &str, instance_id: &str) -> Self {
        Self {
            server_url: server_url.trim_end_matches('/').to_string(),
            api_token: api_token.to_string(),
            instance_id: instance_id.to_string(),
            myhope_user_id: String::new(),
            myhope_user_name: String::new(),
            transport: host_transport(),
            current_user_id: None,
            bound_access_instance_id: None,
            bound_user_app_id: None,
        }
    }

    /// 指定 bind 身份（对应旧构造器后两个可选参数）。
    pub fn with_identity(mut self, myhope_user_id: &str, myhope_user_name: &str) -> Self {
        self.myhope_user_id = myhope_user_id.to_string();
        self.myhope_user_name = myhope_user_name.to_string();
        self
    }

    /// 注入自定义传输（测试用）。真机勿用——默认已是 host 传输。
    pub fn with_transport(mut self, transport: HttpTransport) -> Self {
        self.transport = transport;
        self
    }

    /// `X-MyHope-Instance-ID` 值（构造时固定）。
    pub fn bound_instance_id(&self) -> &str {
        &self.instance_id
    }

    // ====================================================================
    //  认证 / 绑定
    // ====================================================================

    /// PUT /pr-api/api/bind-myhope — 绑定 MyHope 实例（首次）。
    /// 绑定成功后缓存 access_instance_id / user_app_id，并写入 current_user_id。
    pub fn bind_myhope(&mut self) -> Result<BindingInfo> {
        let body = json!({
            "myhope_user_id": self.myhope_user_id,
            "myhope_user_name": self.myhope_user_name,
        });
        let el = self.execute("PUT", "/pr-api/api/bind-myhope", &[] as &[(&str, &str)], Some(&body), &[200, 201])?;
        let info: BindingInfo = parse(&el)?;
        if info.ok {
            self.bound_access_instance_id = info.access_instance_id.clone();
            self.bound_user_app_id = info.user_app_id.clone();
            if !self.myhope_user_id.is_empty() {
                self.current_user_id = Some(self.myhope_user_id.clone());
            }
            log_info(&format!(
                "[MyHope] bindMyHope 成功: access_instance_id={:?}, user_app_id={:?}",
                info.access_instance_id, info.user_app_id
            ));
        }
        Ok(info)
    }

    /// GET /pr-api/api/auth/token-info — token 校验 / 启动检查。
    ///
    /// 服务端中间件 + handler 已强校验 (X-API-Token, X-MyHope-Instance-ID) 绑定存在，
    /// 故 **HTTP 200 即视为绑定有效**；本地 `TokenInfo.valid` 字段服务端不下发、恒为 false，
    /// 不能作为有效性依据。未绑定 / 被顶掉 → 401 → Err。
    pub fn token_info(&mut self) -> Result<TokenInfo> {
        let el = self.execute("GET", "/pr-api/api/auth/token-info", &[] as &[(&str, &str)], None, &[200, 201])?;
        let info: TokenInfo = parse(&el)?;
        if info.access_instance_id.is_some() {
            self.bound_access_instance_id = info.access_instance_id.clone();
        }
        if info.user_app_id.is_some() {
            self.bound_user_app_id = info.user_app_id.clone();
        }
        log_info(&format!("[MyHope] tokenInfo 200 有效: acc={:?}, app={:?}", info.access_instance_id, info.user_app_id));
        Ok(info)
    }

    // ====================================================================
    //  工作空间 / 分支
    // ====================================================================

    /// GET /pr-api/api/workspaces — 查询工作空间列表。
    pub fn list_workspaces(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
    ) -> Result<Vec<WorkspaceInfo>> {
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
        ];
        let el = self.execute("GET", "/pr-api/api/workspaces", &query, None, &[200, 201])?;
        let list: Vec<WorkspaceInfo> = if el.is_array() {
            parse_vec(&el)?
        } else {
            Vec::new()
        };
        log_info(&format!("[MyHope] listWorkspaces 返回 {} 个工作空间", list.len()));
        Ok(list)
    }

    /// POST /pr-api/api/workspaces — 创建工作空间（local-first，id 客户端生成必传）。
    pub fn create_workspace(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        id: &str,
        name: &str,
        user_id: &str,
    ) -> Result<WorkspaceInfo> {
        let body = json!({
            "id": id,
            "name": name,
            "user_id": user_id,
        });
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
        ];
        let el = self.execute("POST", "/pr-api/api/workspaces", &query, Some(&body), &[200, 201])?;
        let info: WorkspaceInfo = parse(&el)?;
        log_info(&format!("[MyHope] createWorkspace 成功: id={}, name={}", info.id, info.name));
        Ok(info)
    }

    /// GET /pr-api/api/branches — 查询分支列表（取 items）。
    pub fn list_branches(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        page: u32,
        per_page: u32,
    ) -> Result<Vec<BranchInfo>> {
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
            ("page", &page.to_string()),
            ("per_page", &per_page.to_string()),
        ];
        let el = self.execute("GET", "/pr-api/api/branches", &query, None, &[200, 201])?;
        let list = el
            .get("items")
            .filter(|v| v.is_array())
            .map(|items| parse_vec(items))
            .transpose()?
            .unwrap_or_default();
        log_info(&format!("[MyHope] listBranches 返回 {} 个分支", list.len()));
        Ok(list)
    }

    /// POST /pr-api/api/branches — 创建分支（local-first，id 客户端生成必传）。
    pub fn create_branch(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        workspace_id: &str,
        id: &str,
        name: &str,
        visibility: &str,
        description: Option<&str>,
    ) -> Result<BranchInfo> {
        let mut body = json!({
            "id": id,
            "access_instance_id": access_instance_id,
            "user_app_id": user_app_id,
            "workspace_id": workspace_id,
            "name": name,
            "visibility": visibility,
        });
        if let Some(desc) = description {
            body["description"] = json!(desc);
        }
        let el = self.execute("POST", "/pr-api/api/branches", &[] as &[(&str, &str)], Some(&body), &[200, 201])?;
        let info: BranchInfo = parse(&el)?;
        log_info(&format!("[MyHope] createBranch 成功: id={}, name={}", info.id, info.name));
        Ok(info)
    }

    // ====================================================================
    //  快照（只读查询；写入一律走 push_oplog 增量，禁止全量推送/导入）
    // ====================================================================

    /// GET /pr-api/api/branches/{branch_id}/snapshot — 读取单元快照。
    pub fn get_snapshot(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        workspace_id: &str,
        branch_id: &str,
        version: Option<u32>,
    ) -> Result<Vec<SnapshotItem>> {
        let mut query: Vec<(&str, String)> = vec![
            ("access_instance_id", access_instance_id.to_string()),
            ("user_app_id", user_app_id.to_string()),
            ("workspace_id", workspace_id.to_string()),
        ];
        if let Some(v) = version {
            query.push(("version", v.to_string()));
        }
        let el = self.execute(
            "GET",
            &format!("/pr-api/api/branches/{branch_id}/snapshot"),
            &query,
            None,
            &[200, 201],
        )?;
        let list = el
            .get("data")
            .filter(|v| v.is_array())
            .map(|data| parse_vec(data))
            .transpose()?
            .unwrap_or_default();
        log_info(&format!("[MyHope] getSnapshot 返回 {} 个 items", list.len()));
        Ok(list)
    }

    // ====================================================================
    //  Oplog
    // ====================================================================

    /// GET /pr-api/api/branches/oplog/head — 单元水位预查。
    pub fn get_oplog_head(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        branch_id: &str,
        workspace_id: &str,
    ) -> Result<OplogHeadInfo> {
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
            ("branch_id", branch_id),
            ("workspace_id", workspace_id),
        ];
        let el = self.execute(
            "GET",
            "/pr-api/api/branches/oplog/head",
            &query,
            None,
            &[200, 201],
        )?;
        let info: OplogHeadInfo = parse(&el)?;
        log_info(&format!("[MyHope] getOplogHead: branch={}, current_seq={}", info.branch_id, info.current_seq));
        Ok(info)
    }

    /// POST /pr-api/api/branches/oplog — 增量推送（基础版）。
    ///
    /// - `branch_ops`: `{"{bid}:{wsid}": {"base_seq": N, "ops": [...]}}`
    /// - 409 也是正常返回（条目 accepted=false，server_max_seq 作新 base_seq）。
    pub fn push_oplog(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        workspace_id: &str,
        branch_ops: &serde_json::Map<String, Value>,
        merge: Option<&Value>,
    ) -> Result<BTreeMap<String, OplogPushResult>> {
        let body = json!({
            "branch_ops": branch_ops,
            "merge": merge.unwrap_or(&Value::Null),
        });
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
            ("workspace_id", workspace_id),
        ];
        let el = self.execute(
            "POST",
            "/pr-api/api/branches/oplog",
            &query,
            Some(&body),
            &[200, 409], // 409 也有 per-unit map 体，照常解析
        )?;
        let mut result = BTreeMap::new();
        if let Some(obj) = el.as_object() {
            for (key, value) in obj {
                result.insert(key.clone(), parse::<OplogPushResult>(value)?);
            }
        }
        Ok(result)
    }

    // ====================================================================
    //  分支保护
    // ====================================================================

    /// GET /pr-api/api/protection-rules/by-branch — 分支保护预检。
    pub fn get_protection_by_branch(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        branch_id: &str,
    ) -> Result<ProtectionInfo> {
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
            ("branch_id", branch_id),
        ];
        let el = self.execute(
            "GET",
            "/pr-api/api/protection-rules/by-branch",
            &query,
            None,
            &[200, 201],
        )?;
        let info: ProtectionInfo = parse(&el)?;
        log_info(&format!("[MyHope] getProtectionByBranch: branch={}, is_protected={}", info.branch_id, info.is_protected));
        Ok(info)
    }

    // ====================================================================
    //  Pull Request（auto-publish）
    // ====================================================================

    /// GET /pr-api/api/pull-requests — 查询分支 PR 列表（可选按 status 过滤）。
    /// 用于 auto-publish 前检查同 source→target 是否已有进行中 PR。
    pub fn list_pull_requests(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        workspace_id: &str,
        branch_id: &str,
        status: Option<&str>,
    ) -> Result<PullRequestListResult> {
        let mut query: Vec<(&str, String)> = vec![
            ("access_instance_id", access_instance_id.to_string()),
            ("user_app_id", user_app_id.to_string()),
            ("workspace_id", workspace_id.to_string()),
            ("branch_id", branch_id.to_string()),
        ];
        if let Some(s) = status {
            query.push(("status", s.to_string()));
        }
        let el = self.execute("GET", "/pr-api/api/pull-requests", &query, None, &[200, 201])?;
        parse(&el)
    }

    /// POST /pr-api/api/pull-requests — 创建 PR（服务端 status 初始为 draft）。
    /// `diff_snapshot` 可选的 diff 快照（普通客户端可不传，由服务端/Web 端生成）。
    pub fn create_pull_request(
        &self,
        access_instance_id: &str,
        user_app_id: &str,
        workspace_id: &str,
        source_branch_id: &str,
        target_branch_id: &str,
        title: &str,
        description: Option<&str>,
        diff_snapshot: Option<&Value>,
    ) -> Result<PullRequestInfo> {
        let mut body = json!({
            "access_instance_id": access_instance_id,
            "user_app_id": user_app_id,
            "workspace_id": workspace_id,
            "source_branch_id": source_branch_id,
            "target_branch_id": target_branch_id,
            "title": title,
        });
        if let Some(desc) = description {
            body["description"] = json!(desc);
        }
        if let Some(snap) = diff_snapshot {
            body["diff_snapshot"] = snap.clone();
        }
        let query = [
            ("access_instance_id", access_instance_id),
            ("user_app_id", user_app_id),
            ("workspace_id", workspace_id),
        ];
        let el = self.execute(
            "POST",
            "/pr-api/api/pull-requests",
            &query,
            Some(&body),
            &[200, 201],
        )?;
        parse(&el)
    }

    // ====================================================================
    //  通用请求骨架（对应旧 execute / buildRequest / buildUri / parseBody / interpretError）
    // ====================================================================

    /// 通用 REST 请求骨架。
    ///
    /// 自动附带 `X-API-Token` / `X-MyHope-Instance-ID` 头。
    /// 状态码在 [ok_statuses] 内 → 解析 body 并 Ok；否则按错误约定（401/403/409/422/400）
    /// 解析为 Err。
    fn execute<Q: AsRef<str>>(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, Q)],
        body: Option<&Value>,
        ok_statuses: &[u16],
    ) -> Result<Value> {
        let mut headers = vec![
            ("X-API-Token".to_string(), self.api_token.clone()),
            ("X-MyHope-Instance-ID".to_string(), self.instance_id.clone()),
        ];
        // 与原插件 MyHopeClient.buildRequest 一致：仅当有请求体时声明 JSON Content-Type
        // （服务端对无该头的 JSON body 返回 415）。
        if body.is_some() {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
        }
        let req = HttpRequest {
            method: method.to_string(),
            url: self.build_uri(path, query),
            headers,
            body: body.map(|b| serde_json::to_vec(b).expect("serialize body")),
            timeout_ms: Some(30_000),
        };
        let resp = (self.transport)(&req).map_err(|e| MyHopeError::new(format!("网络请求失败: {e}")))?;
        let status = resp.status;
        log_info(&format!("[MyHope-API] {method} {path} → HTTP {status}"));
        if ok_statuses.contains(&status) {
            let el = parse_body(resp.text().as_str())?;
            Ok(el)
        } else {
            Err(self.interpret_error(status, resp.text().as_str(), path))
        }
    }

    fn build_uri<Q: AsRef<str>>(&self, path: &str, query: &[(&str, Q)]) -> String {
        let base = format!("{}{}", self.server_url, path);
        if query.is_empty() {
            return base;
        }
        let encoded: Vec<String> = query
            .iter()
            .map(|(k, v)| {
                let k = urlencode(k);
                let v = urlencode(v.as_ref());
                format!("{k}={v}")
            })
            .collect();
        format!("{base}?{}", encoded.join("&"))
    }

    /// 按 myhope 错误约定解析非 2xx 响应。
    fn interpret_error(&self, status: u16, body: &str, path: &str) -> MyHopeError {
        let lowered = body.to_lowercase();
        match status {
            401 => MyHopeError::new("认证无效或未绑定（401）：请检查 X-API-Token 与实例绑定状态"),
            403 if lowered.contains("protection_denied") || lowered.contains("受保护") => {
                MyHopeError::new("分支受保护（protection_denied），无法直接写入")
            }
            409 => MyHopeError::new(format!("OCC 并发冲突（409）：{body}")),
            422 => MyHopeError::new(format!(
                "请求 payload 非法（422，超白名单或 op_type 未知）：{body}"
            )),
            400 if lowered.contains("empty_branch_ops") => {
                MyHopeError::new("empty_branch_ops（无差异）")
            }
            _ => MyHopeError::new(format!("HTTP {status} @ {path}: {}", body.chars().take(500).collect::<String>())),
        }
    }
}

/// 响应体解析：空串 → Null；否则按 JSON 解析。
fn parse_body(body: &str) -> Result<Value> {
    if body.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(body).map_err(|e| MyHopeError::new(format!("响应体不是合法 JSON：{e}")))
}

/// 从 JSON 反序列化为 T。
fn parse<T: DeserializeOwned>(el: &Value) -> Result<T> {
    serde_json::from_value(el.clone()).map_err(|e| MyHopeError::new(format!("响应解析失败: {e}")))
}

/// 从 JSON 反序列化为 Vec<T>（元素级容忍失败：整体失败也算失败）。
fn parse_vec<T: DeserializeOwned>(el: &Value) -> Result<Vec<T>> {
    serde_json::from_value(el.clone()).map_err(|e| MyHopeError::new(format!("响应解析失败: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::model::ItemType;

    /// 构造一个指向 "https://myhope.example" 的 mock 传输客户端。
    fn mock_client(
        handler: impl Fn(&HttpRequest) -> std::result::Result<HttpResponse, String> + 'static,
    ) -> MyHopeClient {
        MyHopeClient::new("https://myhope.example/", "api-tok_test", "mh_test_instance")
            .with_transport(Box::new(handler))
    }

    fn ok_json(status: u16, text: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: text.as_bytes().to_vec(),
        }
    }

    #[test]
    fn build_uri_encodes_query() {
        let client = MyHopeClient::new("https://myhope.example/", "t", "i");
        let uri = client.build_uri(
            "/pr-api/api/workspaces",
            &[
                ("access_instance_id", "acc_abc"),
                ("user_app_id", "app_xy z"),
            ],
        );
        assert_eq!(
            uri,
            "https://myhope.example/pr-api/api/workspaces?access_instance_id=acc_abc&user_app_id=app_xy+z"
        );
    }

    #[test]
    fn build_uri_no_query() {
        let client = MyHopeClient::new("https://myhope.example", "t", "i");
        assert_eq!(client.build_uri("/pr-api/api/token-info", &[] as &[(&str, &str)]), "https://myhope.example/pr-api/api/token-info");
    }

    #[test]
    fn request_carries_auth_headers_and_method() {
        let captured: std::sync::Arc<std::sync::Mutex<Option<HttpRequest>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let cap = captured.clone();
        let mut client = mock_client(move |req| {
            *cap.lock().unwrap() = Some(req.clone());
            Ok(ok_json(200, "{}"))
        });
        let _ = client.token_info();
        let req = captured.lock().unwrap().take().unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.url, "https://myhope.example/pr-api/api/auth/token-info");
        assert!(req.headers.contains(&("X-API-Token".into(), "api-tok_test".into())));
        assert!(req.headers.contains(&("X-MyHope-Instance-ID".into(), "mh_test_instance".into())));
        assert!(req.body.is_none());
        // 无 body 的 GET 不带 Content-Type（与原插件一致）
        assert!(!req.headers.iter().any(|(k, _)| k == "Content-Type"));
    }

    #[test]
    fn request_body_sets_content_type_json() {
        let captured: std::sync::Arc<std::sync::Mutex<Option<HttpRequest>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let cap = captured.clone();
        let mut client = mock_client(move |req| {
            *cap.lock().unwrap() = Some(req.clone());
            Ok(ok_json(200, r#"{"ok":true,"access_instance_id":"acc_9","user_app_id":"app_8"}"#))
        })
        .with_identity("user_1", "张三");
        let _ = client.bind_myhope();
        let req = captured.lock().unwrap().take().unwrap();
        assert!(req.headers.contains(&("Content-Type".into(), "application/json".into())));
        // bind 带 body
        assert!(req.body.is_some());
    }

    #[test]
    fn token_info_parses_and_caches_binding() {
        let mut client = mock_client(|req| {
            assert_eq!(req.url, "https://myhope.example/pr-api/api/auth/token-info");
            Ok(ok_json(
                200,
                r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_2"}"#,
            ))
        });
        let info = client.token_info().unwrap();
        assert!(!info.valid);
        assert_eq!(info.access_instance_id.as_deref(), Some("acc_1"));
        assert_eq!(client.bound_access_instance_id.as_deref(), Some("acc_1"));
        assert_eq!(client.bound_user_app_id.as_deref(), Some("app_2"));
    }

    #[test]
    fn bind_myhope_sets_identity() {
        let mut client = mock_client(|_| {
            Ok(ok_json(
                200,
                r#"{"ok":true,"access_instance_id":"acc_9","user_app_id":"app_8"}"#,
            ))
        })
        .with_identity("user_1", "张三");
        let info = client.bind_myhope().unwrap();
        assert!(info.ok);
        assert_eq!(client.current_user_id.as_deref(), Some("user_1"));
        assert_eq!(client.bound_access_instance_id.as_deref(), Some("acc_9"));
    }

    #[test]
    fn list_workspaces_handles_array() {
        let client = mock_client(|_| {
            Ok(ok_json(
                200,
                r#"[{"id":"ws_1","name":"默认","is_default":true},{"id":"ws_2","name":"团队"}]"#,
            ))
        });
        let workspaces = client.list_workspaces("acc_1", "app_1").unwrap();
        assert_eq!(workspaces.len(), 2);
        assert_eq!(workspaces[0].id, "ws_1");
        assert!(workspaces[0].is_default);
    }

    #[test]
    fn list_branches_reads_items_field() {
        let client = mock_client(|_| {
            Ok(ok_json(
                200,
                r#"{"items":[{"id":"br_1","name":"main","is_primary":true}]}"#,
            ))
        });
        let branches = client.list_branches("acc_1", "app_1", 1, 50).unwrap();
        assert_eq!(branches.len(), 1);
        assert_eq!(branches[0].name, "main");
        assert!(branches[0].is_primary);
    }

    #[test]
    fn get_snapshot_reads_data_array() {
        let client = mock_client(|req| {
            assert!(req.url.contains("/pr-api/api/branches/br_1/snapshot"));
            assert!(req.url.contains("workspace_id=ws_1"));
            Ok(ok_json(
                200,
                r#"{"data":[{"id":"hc_1","parent_id":null,"type":"collection","title":"User"}]}"#,
            ))
        });
        let items = client.get_snapshot("acc_1", "app_1", "ws_1", "br_1", None).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "hc_1");
        assert_eq!(items[0].title, "User");
    }

    #[test]
    fn get_snapshot_tolerates_null_collection_fields() {
        // 真实服务端把 collection 的空参数组/脚本位下发为 null，必须容错为默认空值
        let client = mock_client(|_| {
            Ok(ok_json(
                200,
                r#"{"data":[
                    {"id":"hc_1","parent_id":null,"next_entity_id":"hr_9","type":"collection",
                     "title":"testorg","params":null,"headers":null,"request_variables":null,
                     "auth":null,"body":null,"method":null,"endpoint":null,
                     "pre_request_script":null,"test_script":null,"description":null},
                    {"id":"hr_9","parent_id":"hc_1","next_entity_id":null,"type":"request",
                     "title":"0.顶部封面","method":"GET","endpoint":"{{host}}/api/cover",
                     "params":[],"headers":[],"request_variables":[],
                     "auth":{"authActive":false,"authType":"inherit"},
                     "body":{"body":null,"contentType":null},
                     "pre_request_script":"","test_script":"","description":null}
                ]}"#,
            ))
        });
        let items = client.get_snapshot("acc_1", "app_1", "ws_1", "br_1", None).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].r#type, ItemType::COLLECTION);
        assert!(items[0].params.is_empty());
        assert!(items[0].headers.is_empty());
        assert!(items[0].request_variables.is_empty());
        assert_eq!(items[1].r#type, ItemType::REQUEST);
        assert_eq!(items[1].endpoint.as_deref(), Some("{{host}}/api/cover"));
        let auth = items[1].auth.as_ref().unwrap();
        assert_eq!(auth.auth_type, "inherit");
        assert!(!auth.auth_active);
        let body = items[1].body.as_ref().unwrap();
        assert_eq!(body.content_type, None);
    }

    #[test]
    fn push_oplog_parses_per_unit_map_and_ok_on_409() {
        // 409 也返回 per-unit map，accepted=false + server_max_seq
        let client = mock_client(|req| {
            assert_eq!(req.method, "POST");
            assert_eq!(req.url, "https://myhope.example/pr-api/api/branches/oplog?access_instance_id=acc_1&user_app_id=app_1&workspace_id=ws_1");
            Ok(ok_json(
                409,
                r#"{"br_1:ws_1":{"accepted":false,"server_max_seq":42,"reason":"occ_conflict"}}"#,
            ))
        });
        let mut ops = serde_json::Map::new();
        ops.insert(
            "br_1:ws_1".into(),
            json!({"base_seq": 41, "ops": [{"op_type": "upsert_entity"}]}),
        );
        let result = client.push_oplog("acc_1", "app_1", "ws_1", &ops, None).unwrap();
        assert_eq!(result.len(), 1);
        let unit = &result["br_1:ws_1"];
        assert!(!unit.accepted);
        assert_eq!(unit.server_max_seq, Some(42));
        assert_eq!(unit.reason.as_deref(), Some("occ_conflict"));
    }

    #[test]
    fn unauthorized_maps_to_401_error() {
        let mut client = mock_client(|_| {
            Ok(HttpResponse {
                status: 401,
                headers: vec![],
                body: b"unauthorized".to_vec(),
            })
        });
        let err = client.token_info().unwrap_err();
        assert!(err.message.contains("401"));
    }

    #[test]
    fn protection_denied_maps_to_403_specific_error() {
        let client = mock_client(|_| {
            Ok(HttpResponse {
                status: 403,
                headers: vec![],
                body: b"protection_denied".to_vec(),
            })
        });
        let err = client
            .get_protection_by_branch("acc_1", "app_1", "br_1")
            .unwrap_err();
        assert!(err.message.contains("分支受保护"));
    }

    #[test]
    fn empty_body_parses_to_null() {
        let mut client = mock_client(|_| {
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: vec![],
            })
        });
        // tokenInfo 需要 JSON 对象，空体解析为 Null → parse 应失败（服务端不会返回空 200）
        assert!(client.token_info().is_err());
    }

    #[test]
    fn create_branch_omits_description_when_none() {
        let client = mock_client(|req| {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
            assert_eq!(body["name"], "feat-x");
            assert!(body.get("description").is_none());
            Ok(ok_json(
                200,
                r#"{"id":"br_new","name":"feat-x","visibility":"personal"}"#,
            ))
        });
        let info = client
            .create_branch("acc_1", "app_1", "ws_1", "ws_br_1", "feat-x", "personal", None)
            .unwrap();
        assert_eq!(info.id, "br_new");
    }
}
