//! 设置访问层（对应原插件的 `settings/` 包：AppSettings / ProjectAppSettings / EffectiveSettings）。
//!
//! OpenIDEA 的 settings 是全局 + 项目覆盖两级，由 schema 声明；本项目只声明全局级
//! schema（serverUrl/语言/日志级别/子目录/autoPR/PR 分支）。项目级的选择态（当前工作空间、
//! 分支、目标集合、扫描缓存、表格列宽/搜索历史等）通过 `host::storage` 持久化，键以
//! `proj.` 前缀区分实例避免不同工程串用。

use openidea_plugin::host;

/// API 令牌 secret 名（plugin.toml [[contributes.secrets]] 声明）。
pub const SECRET_API_TOKEN: &str = "api-token";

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
}
