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
    pub button_target: &'static str,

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
            project_all: "项目: 全部",
            project_button_all: "项目: 全部",
            project_single: "项目: {0}",
            project_multi: "项目: {0} +",
            project_none: "项目: (无)",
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
            button_target: "同步目标",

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
            button_target: "Sync Target",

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
        assert_eq!(Labels::format(labels.project_single, &[]), "项目: {0}");
        assert_eq!(Labels::format("no placeholders", &["x"]), "no placeholders");
    }
}
