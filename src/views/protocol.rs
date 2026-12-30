//! HTML body 与 Rust 之间的消息协议（`openidea.postMessage` 的 JSON）。
//!
//! 页面只发「操作意图」，Rust 侧是唯一的状态权威：持久化偏好、过滤/排序结果、
//! 剪贴板与源码跳转都由 Rust 执行。消息解析是纯函数，native 下单测覆盖。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 页面发来的消息。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", rename_all_fields = "camelCase")]
pub enum ClientMessage {
    /// 页面脚本就绪。
    Ready,
    /// 工具窗口的可见状态快照（过滤、排序、勾选、列布局、项目选择）。
    State {
        #[serde(default)]
        state: UiSnapshot,
    },
    /// 复制文本到系统剪贴板。
    Copy { text: String },
    /// 按端点与种类（`url` / `path` / `curl` / `json`）复制。
    CopyEndpoint { key: String, kind: String },
    /// 打开端点对应的方法源码。
    Activate { key: String },
    /// 重新扫描工程。
    Refresh {
        #[serde(default)]
        projects: Vec<String>,
    },
    /// 同步选中端点（由同步/服务层实现）。
    SyncSelected,
    /// 检查选中端点的服务端同步状态（由同步/服务层实现）。
    CheckSync,
    /// 导出可见行为 CSV（由同步/服务层实现）。
    Export,
    /// 打开插件设置页（OpenIDEA 插件设置，`host::open_settings`）。
    Settings,
    /// 搜索视图：执行一次过滤。
    Search {
        #[serde(default)]
        query: String,
        #[serde(default)]
        case_sensitive: bool,
        #[serde(default)]
        word_match: bool,
        #[serde(default = "default_true")]
        ignore_order: bool,
        #[serde(default)]
        module_only: bool,
    },
    /// 搜索视图：追加下一批结果。
    More,
    /// 搜索视图：在历史记录间回溯。
    History {
        #[serde(default)]
        forward: bool,
    },
    /// 搜索弹窗：页面就绪，请求 boot 文案。
    SearchReady,
    /// 目标选择弹窗：页面就绪，请求 boot（集合层级 + 文案 + 当前配置）。
    TargetReady,
    /// 目标选择弹窗：用户确认目标并提交（selected_id 空串=同步到分支根级），随后执行同步。
    SyncTargetChosen {
        #[serde(default)]
        selected_id: String,
        #[serde(default)]
        create_sub_directory: bool,
    },
    /// 目标选择弹窗：用户取消（中止同步，不推送任何数据）。
    SyncTargetCancel,
    /// 设置面板：页面就绪，请求当前配置与目标列表。
    SettingsReady,
    /// 设置面板：重新加载配置。
    SettingsReload,
    /// 设置面板：保存表单。
    SettingsSave {
        #[serde(default)]
        server_url: String,
        #[serde(default)]
        api_token: String,
        #[serde(default)]
        language: String,
        #[serde(default)]
        log_level: String,
        #[serde(default)]
        workspace_id: String,
        #[serde(default)]
        branch_id: String,
        #[serde(default)]
        branch_name: String,
        #[serde(default)]
        auto_publish_pr: bool,
        #[serde(default)]
        pr_target_branch_id: String,
        #[serde(default = "default_true")]
        create_sub_directory: bool,
        #[serde(default)]
        sync_to_global: bool,
    },
    /// 设置面板：校验 Token 并建立绑定。
    SettingsVerify {
        #[serde(default)]
        server_url: String,
        #[serde(default)]
        api_token: String,
        #[serde(default)]
        sync_to_global: bool,
    },
    /// 设置面板：新建工作空间。
    SettingsCreateWorkspace { name: String },
    /// 设置面板：新建分支。
    SettingsCreateBranch { name: String },
}

fn default_true() -> bool {
    true
}

/// 工具窗口的可见状态（页面每次变化时整份回传，避免增量合并的歧义）。
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UiSnapshot {
    #[serde(default)]
    pub filter: String,
    #[serde(default)]
    pub synced_only: bool,
    #[serde(default)]
    pub sort: Option<SortSnapshot>,
    #[serde(default)]
    pub checked: Vec<String>,
    #[serde(default)]
    pub selected_key: Option<String>,
    #[serde(default)]
    pub hidden: Vec<String>,
    #[serde(default)]
    pub widths: BTreeMap<String, u32>,
    #[serde(default)]
    pub projects: Vec<String>,
}

/// 排序状态：列 id + 是否降序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SortSnapshot {
    pub column: SortColumn,
    #[serde(default)]
    pub descending: bool,
}

/// 可排序的列 id。序号列按数值比较，其余按文本比较。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortColumn {
    Index,
    Check,
    Path,
    Controller,
    Method,
    Parameters,
    Project,
}

impl SortColumn {
    /// 列 id（与 HTML `data-col` 一致）。
    pub fn id(self) -> &'static str {
        match self {
            SortColumn::Index => "index",
            SortColumn::Check => "check",
            SortColumn::Path => "path",
            SortColumn::Controller => "controller",
            SortColumn::Method => "method",
            SortColumn::Parameters => "parameters",
            SortColumn::Project => "project",
        }
    }

    /// 由列 id 反查（未知 id 返回 `None`）。
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "index" => SortColumn::Index,
            "check" => SortColumn::Check,
            "path" => SortColumn::Path,
            "controller" => SortColumn::Controller,
            "method" => SortColumn::Method,
            "parameters" => SortColumn::Parameters,
            "project" => SortColumn::Project,
            _ => return None,
        })
    }
}

/// 解析页面消息；非法 JSON 或未知 `op` 返回 `None`（调用方忽略该消息）。
pub fn parse_client_message(text: &str) -> Option<ClientMessage> {
    serde_json::from_str(text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_panel_ops() {
        assert_eq!(parse_client_message(r#"{"op":"ready"}"#), Some(ClientMessage::Ready));
        assert_eq!(
            parse_client_message(r#"{"op":"copy","text":"/api/x"}"#),
            Some(ClientMessage::Copy { text: "/api/x".into() })
        );
        assert_eq!(
            parse_client_message(r#"{"op":"copy-endpoint","key":"k","kind":"curl"}"#),
            Some(ClientMessage::CopyEndpoint { key: "k".into(), kind: "curl".into() })
        );
        assert_eq!(
            parse_client_message(r#"{"op":"activate","key":"k"}"#),
            Some(ClientMessage::Activate { key: "k".into() })
        );
        assert_eq!(
            parse_client_message(r#"{"op":"refresh","projects":["web"]}"#),
            Some(ClientMessage::Refresh { projects: vec!["web".into()] })
        );
        assert_eq!(
            parse_client_message(r#"{"op":"sync-selected"}"#),
            Some(ClientMessage::SyncSelected)
        );
        assert_eq!(parse_client_message(r#"{"op":"check-sync"}"#), Some(ClientMessage::CheckSync));
        assert_eq!(parse_client_message(r#"{"op":"export"}"#), Some(ClientMessage::Export));
        assert_eq!(parse_client_message(r#"{"op":"settings"}"#), Some(ClientMessage::Settings));
    }

    #[test]
    fn parses_state_snapshot_with_defaults() {
        let message = parse_client_message(
            r#"{"op":"state","state":{"filter":"^admin","syncedOnly":true,"sort":{"column":"path","descending":true},"checked":["a","b"],"selectedKey":"a","hidden":["project"],"widths":{"path":320},"projects":["web"]}}"#,
        )
        .unwrap();
        let ClientMessage::State { state } = message else { panic!("{message:?}") };
        assert_eq!(state.filter, "^admin");
        assert!(state.synced_only);
        assert_eq!(state.sort, Some(SortSnapshot { column: SortColumn::Path, descending: true }));
        assert_eq!(state.checked, vec!["a".to_string(), "b".to_string()]);
        assert_eq!(state.widths.get("path").copied(), Some(320));
        assert_eq!(state.projects, vec!["web".to_string()]);

        let ClientMessage::State { state } =
            parse_client_message(r#"{"op":"state"}"#).unwrap()
        else {
            panic!("state without payload")
        };
        assert_eq!(state, UiSnapshot::default());
    }

    #[test]
    fn parses_search_ops_with_semantic_defaults() {
        let message = parse_client_message(
            r#"{"op":"search","query":"order","caseSensitive":true,"wordMatch":true}"#,
        )
        .unwrap();
        let ClientMessage::Search { query, case_sensitive, word_match, ignore_order, module_only } = message
        else {
            panic!("{message:?}")
        };
        assert_eq!(query, "order");
        assert!(case_sensitive && word_match);
        // 忽略词序默认开启（与原型一致）
        assert!(ignore_order);
        assert!(!module_only);

        assert_eq!(parse_client_message(r#"{"op":"more"}"#), Some(ClientMessage::More));
        assert_eq!(
            parse_client_message(r#"{"op":"history","forward":true}"#),
            Some(ClientMessage::History { forward: true })
        );
        assert_eq!(parse_client_message(r#"{"op":"search-ready"}"#), Some(ClientMessage::SearchReady));
    }

    #[test]
    fn parses_target_picker_ops() {
        assert_eq!(parse_client_message(r#"{"op":"target-ready"}"#), Some(ClientMessage::TargetReady));
        assert_eq!(
            parse_client_message(r#"{"op":"sync-target-cancel"}"#),
            Some(ClientMessage::SyncTargetCancel)
        );
        assert_eq!(
            parse_client_message(r#"{"op":"sync-target-chosen","selectedId":"hc_c1","createSubDirectory":true}"#),
            Some(ClientMessage::SyncTargetChosen { selected_id: "hc_c1".into(), create_sub_directory: true })
        );
        assert_eq!(
            parse_client_message(r#"{"op":"sync-target-chosen"}"#),
            Some(ClientMessage::SyncTargetChosen { selected_id: String::new(), create_sub_directory: false })
        );
    }

    #[test]
    fn rejects_unknown_and_malformed_messages() {
        assert_eq!(parse_client_message(""), None);
        assert_eq!(parse_client_message("not json"), None);
        assert_eq!(parse_client_message(r#"{"op":"nope"}"#), None);
        assert_eq!(
            parse_client_message(r#"{"op":"state","state":{"sort":{"column":"bogus"}}}"#),
            None
        );
    }

    #[test]
    fn sort_column_roundtrip() {
        for id in ["index", "check", "path", "controller", "method", "parameters", "project"] {
            let column = SortColumn::from_id(id).unwrap();
            assert_eq!(column.id(), id);
        }
        assert_eq!(SortColumn::from_id("nope"), None);
    }
}
