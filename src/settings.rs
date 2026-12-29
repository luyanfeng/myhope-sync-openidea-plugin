//! 设置访问层（对应原插件的 `settings/` 包：AppSettings / ProjectAppSettings / EffectiveSettings）。
//!
//! OpenIDEA 的 settings 是全局 + 项目覆盖两级，由 schema 声明；本项目只声明全局级
//! schema（serverUrl/语言/日志级别/子目录/autoPR/PR 分支）。项目级的选择态（当前工作空间、
//! 分支、目标集合、扫描缓存、表格列宽/搜索历史等）通过 `host::storage` 持久化，键以
//! `proj.` 前缀区分实例避免不同工程串用。
//!
//! 账号级字段（instanceId/accessInstanceId/userAppId/myhopeUserId/UserName）不分项目，
//! 走 `global.` storage（原插件全局 AppSettings 的对应物）。API Token 存钥匙串（secrets），
//! **只写不可读**：同步服务构造 client 时用 `{{secret:api-token}}` 占位符作
//! `X-API-Token` 头值，由 OpenIDEA host::fetch 按 secrets capability 自动填充
//! （见 myhope/client.rs 与 plugin.toml `[capabilities]`）。

use openidea_plugin::host;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicU64, Ordering};

/// API 令牌 secret 名（plugin.toml [[contributes.secrets]] 声明）。
pub const SECRET_API_TOKEN: &str = "api-token";

/// `X-API-Token` 头占位符：SDK 的 secrets 只写不可读，host::fetch 对 header 值中的
/// `{{secret:<name>}}` 由 IDE 填充为真实密钥（需 `secrets` capability）。
pub const API_TOKEN_SECRET_PLACEHOLDER: &str = "{{secret:api-token}}";

/// 全局（global. 前缀）账号级字段的 storage 键，见 `settings::` 模块。
const KEY_INSTANCE_ID: &str = "instanceId";
const KEY_ACCESS_INSTANCE_ID: &str = "accessInstanceId";
const KEY_USER_APP_ID: &str = "userAppId";
const KEY_MYHOPE_USER_ID: &str = "myhopeUserId";
const KEY_MYHOPE_USER_NAME: &str = "myhopeUserName";

/// 项目级（proj. 前缀）同步目标字段的 storage 键。
const KEY_WORKSPACE_ID: &str = "workspaceId";
const KEY_BRANCH_ID: &str = "branchId";
const KEY_BRANCH_NAME: &str = "branchName";
const KEY_TARGET_COLLECTION_ID: &str = "targetCollectionId";

/// 兜底的 MyHope 用户名（无法从系统取到登录名时）。
const FALLBACK_USER_NAME: &str = "MyHope Plugin";

/// 生成 `mh_`/`idea_` 之类的随机后缀（时间纳秒 + 进程内计数器做 SHA-256，取 16 个 hex 字符）。
fn random_suffix(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let seed = format!("{prefix}:{nanos}:{counter}");
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}_{hex}")
}

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// `X-API-Token` 头占位符（构造 MyHopeClient 时作为 token 传入，host 填充真实密钥）。
pub fn api_token_placeholder() -> &'static str {
    API_TOKEN_SECRET_PLACEHOLDER
}

/// 读取全局实例 id，不存在则生成 `mh_` 并持久化（每次读取幂等；对应
/// `AppSettings.getOrCreateInstanceId`）。
pub fn get_or_create_instance_id() -> String {
    if let Some(cached) = global_storage_get(KEY_INSTANCE_ID) {
        if !cached.is_empty() {
            return cached;
        }
    }
    let generated = random_suffix("mh");
    let _ = global_storage_set(KEY_INSTANCE_ID, &generated);
    generated
}

/// 读取全局 MyHope 用户标识，不存在则生成 `idea_` 并持久化；首次生成时顺带补全用户名
/// （对应 `AppSettings.getOrCreateMyHopeUserId`）。
pub fn get_or_create_myhope_user_id() -> String {
    if let Some(cached) = global_storage_get(KEY_MYHOPE_USER_ID) {
        if !cached.is_empty() {
            return cached;
        }
    }
    let generated = random_suffix("idea");
    let _ = global_storage_set(KEY_MYHOPE_USER_ID, &generated);
    if myhope_user_name().is_empty() {
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| FALLBACK_USER_NAME.to_string());
        let _ = global_storage_set(KEY_MYHOPE_USER_NAME, &user);
    }
    generated
}

/// 读取全局 MyHope 用户名（绑定用显示名）。
pub fn myhope_user_name() -> String {
    global_storage_get(KEY_MYHOPE_USER_NAME).unwrap_or_default()
}

/// 读取绑定后的 access_instance_id（全局）。
pub fn access_instance_id() -> String {
    global_storage_get(KEY_ACCESS_INSTANCE_ID).unwrap_or_default()
}

/// 读取绑定后的 user_app_id（全局）。
pub fn user_app_id() -> String {
    global_storage_get(KEY_USER_APP_ID).unwrap_or_default()
}

/// 绑定信息写回（对应 `EffectiveSettings.writeBackBinding`）。
///
/// 本项目设置层为全局单层（无项目级账号覆盖，见本文件头注），故统一写全局：
/// 项目覆盖分层在 OpenIDEA 版中由「选择态存 proj.、账号态存 global.」天然实现。
pub fn write_back_binding(access_instance_id: Option<&str>, user_app_id: Option<&str>) {
    if let Some(acc) = access_instance_id.filter(|s| !s.is_empty()) {
        let _ = global_storage_set(KEY_ACCESS_INSTANCE_ID, acc);
    }
    if let Some(app) = user_app_id.filter(|s| !s.is_empty()) {
        let _ = global_storage_set(KEY_USER_APP_ID, app);
    }
}

/// 项目级：目标工作空间 id（对应 ProjectAppSettings.workspaceId）。
pub fn project_workspace_id() -> String {
    project_storage_get(KEY_WORKSPACE_ID).unwrap_or_default()
}

pub fn set_project_workspace_id(id: &str) {
    let _ = project_storage_set(KEY_WORKSPACE_ID, id);
}

/// 项目级：目标分支 id（对应 ProjectAppSettings.branchId）。
pub fn project_branch_id() -> String {
    project_storage_get(KEY_BRANCH_ID).unwrap_or_default()
}

pub fn set_project_branch_id(id: &str) {
    let _ = project_storage_set(KEY_BRANCH_ID, id);
}

/// 项目级：目标分支名（按名匹配/创建，对应 ProjectAppSettings.branchName）。
pub fn project_branch_name() -> String {
    project_storage_get(KEY_BRANCH_NAME).unwrap_or_default()
}

pub fn set_project_branch_name(name: &str) {
    let _ = project_storage_set(KEY_BRANCH_NAME, name);
}

/// 项目级：上次选择的同步目标集合 id（空=根级，对应 ProjectAppSettings.targetCollectionId）。
pub fn project_target_collection_id() -> String {
    project_storage_get(KEY_TARGET_COLLECTION_ID).unwrap_or_default()
}

pub fn set_project_target_collection_id(id: &str) {
    let _ = project_storage_set(KEY_TARGET_COLLECTION_ID, id);
}

/// storage 键前缀（项目级选择态）。
pub const STORAGE_PREFIX: &str = "proj.";

/// storage 顶层（全局共享，如近期 workspace 列表）。
pub const STORAGE_GLOBAL_PREFIX: &str = "global.";

/// 读取服务器地址（schema: serverUrl）。
pub fn server_url() -> String {
    host::setting_string("serverUrl").unwrap_or_default()
}

/// 读取界面语言（schema: language），缺省 en。
pub fn language() -> String {
    host::setting_string("language")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "en".to_string())
}

/// 读取日志级别（schema: logLevel），缺省 INFO。
pub fn log_level() -> String {
    host::setting_string("logLevel")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "INFO".to_string())
}

/// 读取是否按模块创建子目录（schema: createSubDirectory），缺省 true。
pub fn create_sub_directory() -> bool {
    host::setting_bool("createSubDirectory").unwrap_or(true)
}

/// 读取是否自动发布 PR（schema: autoPublishPr），缺省 false。
pub fn auto_publish_pr() -> bool {
    host::setting_bool("autoPublishPr").unwrap_or(false)
}

/// 读取 PR 目标分支（schema: prTargetBranchId），空则不自动创建 PR。
pub fn pr_target_branch_id() -> String {
    host::setting_string("prTargetBranchId").unwrap_or_default()
}

/// API 令牌是否已存。
pub fn has_api_token() -> bool {
    host::secret_is_set(SECRET_API_TOKEN)
}

/// 写入 API 令牌到系统钥匙串。
pub fn set_api_token(token: &str) -> Result<(), String> {
    host::secret_set(SECRET_API_TOKEN, token).map_err(|e| format!("保存 API 令牌失败: {e}"))
}

/// 删除 API 令牌。
pub fn clear_api_token() -> Result<(), String> {
    host::secret_delete(SECRET_API_TOKEN).map_err(|e| format!("删除 API 令牌失败: {e}"))
}

/// 项目级 storage 读取（带 `proj.` 前缀，避免不同工程串用）。
pub fn project_storage_get(key: &str) -> Option<String> {
    host::storage::get(&format!("{STORAGE_PREFIX}{key}")).ok().flatten()
}

/// 项目级 storage 写入。
pub fn project_storage_set(key: &str, value: &str) -> Result<(), String> {
    host::storage::set(&format!("{STORAGE_PREFIX}{key}"), value)
        .map_err(|e| format!("storage_set({key}) failed: {e}"))
}

/// 项目级 storage 删除。
pub fn project_storage_delete(key: &str) -> Result<(), String> {
    host::storage::delete(&format!("{STORAGE_PREFIX}{key}"))
        .map_err(|e| format!("storage_delete({key}) failed: {e}"))
}

/// 全局 storage 读取（近期 workspace 列表等跨工程数据）。
pub fn global_storage_get(key: &str) -> Option<String> {
    host::storage::get(&format!("{STORAGE_GLOBAL_PREFIX}{key}")).ok().flatten()
}

/// 全局 storage 写入（绑定/实例/用户标识等跨工程数据）。
pub fn global_storage_set(key: &str, value: &str) -> Result<(), String> {
    host::storage::set(&format!("{STORAGE_GLOBAL_PREFIX}{key}"), value)
        .map_err(|e| format!("storage_set({key}) failed: {e}"))
}

/// 校验基础配置是否就绪（服务器地址 + API 令牌）。
pub fn effective_ready_state() -> Result<String, String> {
    let url = server_url();
    if url.trim().is_empty() {
        return Err("未配置 MyHope Server URL（插件设置）".to_string());
    }
    if !has_api_token() {
        return Err("未配置 MyHope API Token（插件设置 › 凭据）".to_string());
    }
    Ok(url)
}

// ========================================================================
//  单测：settings 依赖 host，native 下经 mock 验证取值/持久化逻辑
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn reads_settings_from_mock() {
        let host = MockHost::install();
        host.set_setting("serverUrl", "\"http://myhope.example:3462\"");
        host.set_setting("createSubDirectory", "false");
        host.set_setting("language", "\"zh\"");
        assert_eq!(server_url(), "http://myhope.example:3462");
        assert!(!create_sub_directory());
        assert_eq!(language(), "zh");
    }

    #[test]
    fn defaults_when_unset() {
        let _host = MockHost::install();
        // 未设置 → seed 默认
        assert_eq!(language(), "en");
        assert!(create_sub_directory());
        assert_eq!(log_level(), "INFO");
        assert!(!auto_publish_pr());
        assert!(!has_api_token());
    }

    #[test]
    fn project_storage_roundtrip() {
        let _host = MockHost::install();
        project_storage_set("workspaceId", "ws-1").unwrap();
        assert_eq!(project_storage_get("workspaceId").as_deref(), Some("ws-1"));
        project_storage_delete("workspaceId").unwrap();
        assert_eq!(project_storage_get("workspaceId"), None);
    }

    #[test]
    fn instance_id_generated_once_and_persisted() {
        let _host = MockHost::install();
        let first = get_or_create_instance_id();
        assert!(first.starts_with("mh_"));
        assert_eq!(first.len(), 3 + 16);
        // 二次读取幂等
        assert_eq!(get_or_create_instance_id(), first);
        // 已持久化在 global storage
        assert_eq!(global_storage_get("instanceId").as_deref(), Some(first.as_str()));
    }

    #[test]
    fn myhope_user_id_generated_with_name_fallback() {
        let _host = MockHost::install();
        let uid = get_or_create_myhope_user_id();
        assert!(uid.starts_with("idea_"));
        assert_eq!(uid.len(), 5 + 16);
        assert_eq!(get_or_create_myhope_user_id(), uid);
        // 用户名有值（本机 USER 或兜底）
        assert!(!myhope_user_name().is_empty());
    }

    #[test]
    fn binding_write_back_roundtrip() {
        let _host = MockHost::install();
        assert!(access_instance_id().is_empty());
        write_back_binding(Some("acc_1"), Some("app_2"));
        assert_eq!(access_instance_id(), "acc_1");
        assert_eq!(user_app_id(), "app_2");
        // 空值不覆盖
        write_back_binding(None, Some("app_3"));
        assert_eq!(access_instance_id(), "acc_1");
        assert_eq!(user_app_id(), "app_3");
    }

    #[test]
    fn project_sync_target_fields_roundtrip() {
        let _host = MockHost::install();
        set_project_workspace_id("ws_9");
        set_project_branch_id("br_9");
        set_project_branch_name("feat/main-v2");
        set_project_target_collection_id("hc_tgt");
        assert_eq!(project_workspace_id(), "ws_9");
        assert_eq!(project_branch_id(), "br_9");
        assert_eq!(project_branch_name(), "feat/main-v2");
        assert_eq!(project_target_collection_id(), "hc_tgt");
    }

    #[test]
    fn api_token_placeholder_is_a_secret_ref() {
        assert_eq!(api_token_placeholder(), "{{secret:api-token}}");
    }
}
