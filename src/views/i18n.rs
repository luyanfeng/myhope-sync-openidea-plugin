//! 界面文案（对应旧插件 `messages/MyHopeSyncBundle*.properties`）。
//!
//! 语言取插件设置 `language`：`zh*` 走中文，其余走英文。文案集中在这里，HTML/JS
//! 需要展示的标签随初始数据一并下发。

/// 界面文案集合。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Labels {
    pub column_index: &'static str,
    pub column_check: &'static str,
    pub column_path: &'static str,
    pub column_controller: &'static str,
    pub column_method: &'static str,
    pub column_parameters: &'static str,
    pub column_project: &'static str,

    pub filter_placeholder: &'static str,
    pub filter_synced_only: &'static str,
    /// 已扫描到行但被过滤条件全部滤掉时的空表提示。
    pub filter_no_match: &'static str,
    pub project_all: &'static str,
    pub project_button_all: &'static str,
    pub project_all_popup: &'static str,
    pub project_single: &'static str,
    pub project_multi: &'static str,
    pub project_none: &'static str,
    pub project_invert: &'static str,

    pub button_refresh: &'static str,
    pub button_sync_selected: &'static str,
    pub button_check_sync: &'static str,
    pub button_select_all: &'static str,
    pub button_invert: &'static str,
    pub button_select_label: &'static str,
    pub button_stats_format: &'static str,
    pub button_columns: &'static str,
    pub button_export: &'static str,
    pub button_settings: &'static str,

    pub status_ready: &'static str,
    pub status_copy_hint: &'static str,
    pub status_scanning: &'static str,
    pub status_scan_result: &'static str,
    pub status_scan_failed: &'static str,
    pub elapsed_placeholder: &'static str,

    pub ctx_copy_url: &'static str,
    pub ctx_copy_path: &'static str,
    pub ctx_copy_curl: &'static str,
    pub ctx_copy_json: &'static str,
    pub copied: &'static str,
    pub copy_failed: &'static str,

    pub service_pending: &'static str,
    pub navigate_failed: &'static str,
    pub no_project: &'static str,

    pub search_title: &'static str,
    pub search_placeholder: &'static str,
    pub search_type_to_search: &'static str,
    pub search_searching: &'static str,
    pub search_no_match: &'static str,
    pub search_limit_module: &'static str,
    pub search_no_module: &'static str,
    pub search_load_more: &'static str,
    pub search_case_sensitive: &'static str,
    pub search_word_match: &'static str,
    pub search_ignore_order: &'static str,
    pub search_navigate_hint: &'static str,
    pub search_history_hint: &'static str,
    pub search_no_scan: &'static str,

    // ---- 设置面板（对齐旧插件 ProjectAppSettingsConfigurable 文案）----
    pub settings_title: &'static str,
    pub settings_group_server: &'static str,
    pub settings_server_url: &'static str,
    pub settings_api_token: &'static str,
    pub settings_instance_id: &'static str,
    pub settings_show_tokens: &'static str,
    pub settings_show_tokens_comment: &'static str,
    pub settings_sync_to_global: &'static str,
    pub settings_sync_to_global_comment: &'static str,
    pub settings_verify: &'static str,
    pub settings_verify_enter_url: &'static str,
    pub settings_verify_enter_token: &'static str,
    pub settings_verify_verifying: &'static str,
    pub settings_verify_success: &'static str,
    pub settings_saved: &'static str,
    pub settings_verify_bound: &'static str,
    pub settings_verify_not_bound: &'static str,
    pub settings_verify_failed: &'static str,
    pub settings_group_target: &'static str,
    pub settings_workspace: &'static str,
    pub settings_branch: &'static str,
    pub settings_create_workspace: &'static str,
    pub settings_create_branch: &'static str,
    pub settings_workspace_name: &'static str,
    pub settings_branch_name: &'static str,
    pub settings_target_comment: &'static str,
    pub settings_group_pr: &'static str,
    pub settings_auto_publish_pr: &'static str,
    pub settings_auto_publish_pr_comment: &'static str,
    pub settings_pr_target_branch: &'static str,
    pub settings_pr_comment: &'static str,
    pub settings_group_language: &'static str,
    pub settings_language: &'static str,
    pub settings_language_comment: &'static str,
    pub settings_use_global_default: &'static str,
    pub settings_group_logging: &'static str,
    pub settings_log_level: &'static str,
    pub settings_logging_comment: &'static str,
    pub settings_subdir: &'static str,
    pub settings_subdir_comment: &'static str,
    pub settings_group_note: &'static str,
    pub settings_note: &'static str,
    pub settings_apply: &'static str,
    pub settings_cancel: &'static str,
    pub settings_token_stored: &'static str,
    pub settings_token_empty: &'static str,

    // ---- 同步选中确认框 + 目标选择弹窗（对齐旧插件 dialog.confirmSync / TargetPickerDialog）----
    pub sync_confirm_title: &'static str,
    pub sync_confirm_body: &'static str,
    pub sync_target_not_configured: &'static str,
    pub sync_snapshot_failed: &'static str,
    pub target_title: &'static str,
    pub target_workspace: &'static str,
    pub target_branch: &'static str,
    pub target_root: &'static str,
    pub target_confirm: &'static str,
    pub target_path_none: &'static str,
    pub target_path_prefix: &'static str,
    pub target_syncing: &'static str,
    pub target_done: &'static str,
    pub target_failed: &'static str,
    pub target_error: &'static str,
}

macro_rules! labels_zh {
    () => {
        Labels {
            column_index: "#",
            column_check: "选中",
            column_path: "路径",
            column_controller: "接口类",
            column_method: "方法",
            column_parameters: "参数",
            column_project: "项目",

            filter_placeholder: "^为排除，按方法/路径/接口类过滤...",
            filter_synced_only: "仅已同步",
            filter_no_match: "无匹配行（调整过滤条件）",
            project_all: "项目:全部",
            project_button_all: "项目:全部",
            project_all_popup: "全部项目",
            project_single: "项目:{0}",
            project_multi: "项目:{0} +",
            project_none: "项目:(无)",
            project_invert: "反选",

            button_refresh: "刷新",
            button_sync_selected: "同步选中",
            button_check_sync: "检查同步状态",
            button_select_all: "全选",
            button_invert: "反选",
            button_select_label: "选择:",
            button_stats_format: "选中 {0}  未选 {1}  |  已同步 {2}  未同步 {3}",
            button_columns: "设置列显隐",
            button_export: "导出 CSV",
            button_settings: "设置（插件项）",

            status_ready: "就绪，点击\"刷新\"扫描",
            status_copy_hint: "按 Ctrl+C 复制单元格",
            status_scanning: "正在扫描...",
            status_scan_result: "上次扫描: {0} 端点 / {1} Controller ({2})",
            status_scan_failed: "扫描失败: {0}",
            elapsed_placeholder: "耗时: --",

            ctx_copy_url: "复制完整 URL",
            ctx_copy_path: "复制 Path",
            ctx_copy_curl: "复制 cURL",
            ctx_copy_json: "复制 JSON",
            copied: "已复制到剪贴板",
            copy_failed: "复制失败: {0}",

            service_pending: "该动作由同步服务层接入后生效（当前 UI 版本未接通）",
            navigate_failed: "无法定位源码: {0}",
            no_project: "请先打开一个工程",

            search_title: "接口搜索",
            search_placeholder: "按路径、方法、Controller 或注释搜索…",
            search_type_to_search: "输入以搜索接口…",
            search_searching: "搜索中…",
            search_no_match: "无匹配接口",
            search_limit_module: "仅限当前模块",
            search_no_module: "当前未打开文件/模块",
            search_load_more: "显示更多（{0}/{1}）",
            search_case_sensitive: "区分大小写",
            search_word_match: "拆词匹配",
            search_ignore_order: "忽略词序",
            search_navigate_hint: "Enter / 双击跳转源码",
            search_history_hint: "Alt+A 历史回溯",
            search_no_scan: "尚未扫描到接口，请在工具窗口点击刷新",

            settings_title: "MyHope Sync 设置",
            settings_group_server: "MyHope 服务器配置",
            settings_server_url: "服务器地址:",
            settings_api_token: "API Token:",
            settings_instance_id: "实例 ID:",
            settings_show_tokens: "显示令牌",
            settings_show_tokens_comment: "显示/隐藏令牌值",
            settings_sync_to_global: "将验证结果同步到全局默认",
            settings_sync_to_global_comment: "勾选后，验证按钮会将服务器地址、API Token 与绑定信息写入全局默认模板（而非仅本项目）。",
            settings_verify: "验证",
            settings_verify_enter_url: "请先输入服务器地址。",
            settings_verify_enter_token: "请先输入 API Token。",
            settings_verify_verifying: "验证中...",
            settings_verify_success: "连接成功",
            settings_saved: "设置已保存",
            settings_verify_bound: "绑定成功",
            settings_verify_not_bound: "Token 无效或未绑定",
            settings_verify_failed: "连接失败: {0}",
            settings_group_target: "同步目标",
            settings_workspace: "工作空间:",
            settings_branch: "分支:",
            settings_create_workspace: "新建工作空间...",
            settings_create_branch: "新建分支...",
            settings_workspace_name: "工作空间名称:",
            settings_branch_name: "分支名称:",
            settings_target_comment: "先验证连接，再选择或新建工作空间与分支。",
            settings_group_pr: "自动发布 PR",
            settings_auto_publish_pr: "同步成功后自动创建 PR",
            settings_auto_publish_pr_comment: "自动将变更发布到目标分支。",
            settings_pr_target_branch: "PR 目标分支:",
            settings_pr_comment: "从同步分支向目标分支创建 PR；已有进行中的 PR 时不重复创建。",
            settings_group_language: "显示语言",
            settings_language: "语言:",
            settings_language_comment: "重启工具窗口或点击刷新后生效",
            settings_use_global_default: "（使用全局默认）",
            settings_group_logging: "调试日志",
            settings_log_level: "日志级别:",
            settings_logging_comment: "控制插件工具窗口和日志中的调试输出",
            settings_subdir: "以项目名生成子目录",
            settings_subdir_comment: "按模块/项目名为 Controller 集合创建父级集合",
            settings_group_note: "说明",
            settings_note: "同步将以增量（oplog）方式更新目标分支快照，无变化时不推送。",
            settings_apply: "应用",
            settings_cancel: "取消",
            settings_token_stored: "已保存（重新输入可替换）",
            settings_token_empty: "未设置",
            sync_confirm_title: "确认同步",
            sync_confirm_body: "确认同步 {0} 个选中端点？",
            sync_target_not_configured: "请先在设置面板选择工作空间与分支",
            sync_snapshot_failed: "获取目标集合失败",
            target_title: "选择同步目标",
            target_workspace: "工作空间",
            target_branch: "分支",
            target_root: "根级",
            target_confirm: "同步",
            target_path_none: "未选择（同步到根级）",
            target_path_prefix: "目标：",
            target_syncing: "同步中…",
            target_done: "同步完成",
            target_failed: "同步失败",
            target_error: "错误",
        }
    };
}

macro_rules! labels_en {
    () => {
        Labels {
            column_index: "#",
            column_check: "Selected",
            column_path: "Path",
            column_controller: "Controller",
            column_method: "Method",
            column_parameters: "Parameters",
            column_project: "Project",

            filter_placeholder: "Filter by method/path/controller (^ to exclude)…",
            filter_synced_only: "Sync'd only",
            filter_no_match: "No matching rows (adjust the filter)",
            project_all: "Project: All",
            project_button_all: "Project: All",
            project_all_popup: "All Projects",
            project_single: "Project: {0}",
            project_multi: "Project: {0} +",
            project_none: "Project: (none)",
            project_invert: "Invert",

            button_refresh: "Refresh",
            button_sync_selected: "Sync selected",
            button_check_sync: "Check sync status",
            button_select_all: "Select all",
            button_invert: "Invert",
            button_select_label: "Select:",
            button_stats_format: "Selected {0}  Unselected {1}  |  Synced {2}  Unsynced {3}",
            button_columns: "Columns",
            button_export: "Export CSV",
            button_settings: "Settings",

            status_ready: "Ready. Click \"Refresh\" to scan.",
            status_copy_hint: "Ctrl+C copies the cell",
            status_scanning: "Scanning…",
            status_scan_result: "Last scan: {0} endpoints / {1} controllers ({2})",
            status_scan_failed: "Scan failed: {0}",
            elapsed_placeholder: "Elapsed: --",

            ctx_copy_url: "Copy full URL",
            ctx_copy_path: "Copy path",
            ctx_copy_curl: "Copy as cURL",
            ctx_copy_json: "Copy as JSON",
            copied: "Copied to clipboard",
            copy_failed: "Copy failed: {0}",

            service_pending: "This action needs the sync service layer, which this UI build does not wire yet.",
            navigate_failed: "Cannot locate the source: {0}",
            no_project: "Open a project first",

            search_title: "Search endpoints",
            search_placeholder: "Search by path, method, controller or description…",
            search_type_to_search: "Type to search endpoints…",
            search_searching: "Searching…",
            search_no_match: "No matching endpoint",
            search_limit_module: "This module only",
            search_no_module: "No file/module is open",
            search_load_more: "Show more ({0}/{1})",
            search_case_sensitive: "Case sensitive",
            search_word_match: "Split words",
            search_ignore_order: "Ignore order",
            search_navigate_hint: "Enter / double-click opens the source",
            search_history_hint: "Alt+A history",
            search_no_scan: "No endpoints scanned yet. Refresh the tool window first.",

            settings_title: "MyHope Sync Settings",
            settings_group_server: "MyHope Server Configuration",
            settings_server_url: "Server URL:",
            settings_api_token: "API Token:",
            settings_instance_id: "Instance ID:",
            settings_show_tokens: "Show tokens",
            settings_show_tokens_comment: "Show/hide token values",
            settings_sync_to_global: "Save verified settings to global defaults",
            settings_sync_to_global_comment: "When checked, verify writes the server URL, API Token and binding info to the global default template instead of this project only.",
            settings_verify: "Verify",
            settings_verify_enter_url: "Please enter Server URL first.",
            settings_verify_enter_token: "Please enter API Token.",
            settings_verify_verifying: "Verifying...",
            settings_verify_success: "Connection successful",
            settings_saved: "Settings saved",
            settings_verify_bound: "Bound successfully",
            settings_verify_not_bound: "Token invalid or not bound",
            settings_verify_failed: "Connection failed: {0}",
            settings_group_target: "Sync Target",
            settings_workspace: "Workspace:",
            settings_branch: "Branch:",
            settings_create_workspace: "New Workspace...",
            settings_create_branch: "New Branch...",
            settings_workspace_name: "Workspace name:",
            settings_branch_name: "Branch name:",
            settings_target_comment: "Verify the connection first, then select or create a Workspace and Branch.",
            settings_group_pr: "Auto Publish PR",
            settings_auto_publish_pr: "Auto-create a PR after a successful sync",
            settings_auto_publish_pr_comment: "Publish changes to the target branch automatically.",
            settings_pr_target_branch: "PR Target Branch:",
            settings_pr_comment: "Create a PR from the sync branch to the target branch. Existing in-progress PRs are not duplicated.",
            settings_group_language: "Display Language",
            settings_language: "Language:",
            settings_language_comment: "Restart tool window or click Refresh to apply.",
            settings_use_global_default: "(Use global default)",
            settings_group_logging: "Debug Logging",
            settings_log_level: "Log Level:",
            settings_logging_comment: "Controls debug output in plugin tool window and logs.",
            settings_subdir: "Create sub-directories by project name",
            settings_subdir_comment: "Create a collection per module/project above controller collections",
            settings_group_note: "Note",
            settings_note: "Sync appends incrementally to the target branch snapshot via oplog (no-op when nothing changed).",
            settings_apply: "Apply",
            settings_cancel: "Cancel",
            settings_token_stored: "Stored (enter a new value to replace)",
            settings_token_empty: "Not set",
            sync_confirm_title: "Confirm Sync",
            sync_confirm_body: "Sync {0} selected endpoints?",
            sync_target_not_configured: "Select a workspace and branch in Settings first",
            sync_snapshot_failed: "Failed to load target collections",
            target_title: "Select Sync Target",
            target_workspace: "Workspace",
            target_branch: "Branch",
            target_root: "Root",
            target_confirm: "Sync",
            target_path_none: "None (sync to root)",
            target_path_prefix: "Target: ",
            target_syncing: "Syncing…",
            target_done: "Sync finished",
            target_failed: "Sync failed",
            target_error: "Error",
        }
    };
}

/// 按语言取文案集合（`zh`/`zh-CN` 等前缀走中文）。
pub fn labels(language: &str) -> Labels {
    if language.trim().to_ascii_lowercase().starts_with("zh") {
        labels_zh!()
    } else {
        labels_en!()
    }
}

impl Labels {
    /// 复用状态栏模板：`{0}` 起的占位符按参数依次替换（缺失参数保留原占位符）。
    pub fn format(template: &str, args: &[&str]) -> String {
        let mut out = String::with_capacity(template.len());
        let chars: Vec<char> = template.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            if chars[i] == '{' {
                if let Some(close) = chars[i + 1..].iter().position(|c| *c == '}') {
                    let idx_text: String = chars[i + 1..i + 1 + close].iter().collect();
                    if let Ok(index) = idx_text.parse::<usize>() {
                        if let Some(arg) = args.get(index) {
                            out.push_str(arg);
                            i += close + 2;
                            continue;
                        }
                    }
                }
            }
            out.push(chars[i]);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_language_by_prefix() {
        assert_eq!(labels("zh").column_path, "路径");
        assert_eq!(labels("zh-CN").button_refresh, "刷新");
        assert_eq!(labels("en").column_path, "Path");
        assert_eq!(labels("").filter_synced_only, "Sync'd only");
    }

    #[test]
    fn formats_placeholders() {
        let labels = labels("zh");
        let text = Labels::format(labels.status_scan_result, &["12", "3", "core, web"]);
        assert_eq!(text, "上次扫描: 12 端点 / 3 Controller (core, web)");
        // 缺参数时保留原样，便于发现问题
        assert_eq!(Labels::format(labels.project_single, &[]), "项目:{0}");
        assert_eq!(Labels::format("no placeholders", &["x"]), "no placeholders");
    }
}
