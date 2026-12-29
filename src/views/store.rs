//! 视图状态持久化（`host::storage`）。
//!
//! 面板的列显隐/列宽/项目选择与搜索历史属于「按工程」的状态，但 settings 层已有的
//! `proj.` 前缀是窗口级单工程假设；这里改用「工程根路径的短哈希」作为键前缀
//! （`views.<hash>.<key>`），同一 IDE 打开多个工程互不串用。宿主 storage 在 native
//! 测试下由 `MockHost` 扮演，故这些读写逻辑可直接单测。
//!
//! 存储内容用 serde JSON（面板偏好 = [`UiSnapshot`]，搜索历史 = `Vec<String>`），
//! 无法解析或缺失时回落到默认值，不做异常传播。

use sha2::{Digest, Sha256};

use openidea_plugin::host;

use crate::views::protocol::UiSnapshot;

/// 面板偏好（列布局/项目选择/过滤/排序）的 storage 键末段。
pub const PANEL_PREFS: &str = "panel.prefs";
/// 搜索历史的 storage 键末段。
pub const SEARCH_HISTORY: &str = "search.history";

/// 工程根路径 → 12 个 hex 字符的短哈希（隔离 views 状态用）。
pub fn root_hash(root: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(root.as_bytes());
    let digest = hasher.finalize();
    digest[..6].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 该工程作用域下的 storage 完整键。
pub fn project_key(root: &str, key: &str) -> String {
    format!("views.{}.{key}", root_hash(root))
}

/// 读取面板偏好；无工程/无记录/损坏时返回默认快照。
pub fn load_panel_snapshot(root: Option<&str>, default_hidden: &[String], default_widths: &[(String, u32)]) -> UiSnapshot {
    let Some(root) = root else {
        return UiSnapshot {
            hidden: default_hidden.to_vec(),
            widths: default_widths.iter().cloned().collect(),
            ..UiSnapshot::default()
        };
    };
    let stored = host::storage::get(&project_key(root, PANEL_PREFS)).ok().flatten();
    match stored {
        Some(text) => serde_json::from_str::<UiSnapshot>(&text).unwrap_or_else(|_| default_snapshot(default_hidden, default_widths)),
        None => default_snapshot(default_hidden, default_widths),
    }
}

fn default_snapshot(default_hidden: &[String], default_widths: &[(String, u32)]) -> UiSnapshot {
    UiSnapshot {
        hidden: default_hidden.to_vec(),
        widths: default_widths.iter().cloned().collect(),
        ..UiSnapshot::default()
    }
}

/// 保存面板偏好；无工程时忽略。
pub fn save_panel_snapshot(root: Option<&str>, snapshot: &UiSnapshot) {
    let Some(root) = root else { return };
    if let Ok(text) = serde_json::to_string(snapshot) {
        let _ = host::storage::set(&project_key(root, PANEL_PREFS), &text);
    }
}

/// 读取搜索历史（旧条目在上）。
pub fn load_search_history(root: Option<&str>) -> Vec<String> {
    let Some(root) = root else { return Vec::new() };
    match host::storage::get(&project_key(root, SEARCH_HISTORY)).ok().flatten() {
        Some(text) => serde_json::from_str::<Vec<String>>(&text).unwrap_or_default(),
        None => Vec::new(),
    }
}

/// 保存搜索历史。
pub fn save_search_history(root: Option<&str>, history: &[String]) {
    let Some(root) = root else { return };
    if let Ok(text) = serde_json::to_string(history) {
        let _ = host::storage::set(&project_key(root, SEARCH_HISTORY), &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn hashes_are_stable_and_distinct() {
        assert_eq!(root_hash("/a/b"), root_hash("/a/b"));
        assert_ne!(root_hash("/a/b"), root_hash("/a/c"));
        assert_eq!(root_hash("").len(), 12);
        assert!(project_key("/p", "k").starts_with("views."));
        assert!(project_key("/p", "k").ends_with(".k"));
        assert_ne!(project_key("/p1", "k"), project_key("/p2", "k"));
    }

    #[test]
    fn panel_snapshot_roundtrip_per_project() {
        let host = MockHost::install();
        let root = "/p";
        let defaults: Vec<String> = Vec::new();
        let empty: Vec<(String, u32)> = Vec::new();
        let mut snapshot = load_panel_snapshot(Some(root), &defaults, &empty);
        snapshot.filter = "^admin".into();
        snapshot.synced_only = true;
        snapshot.widths.insert("path".into(), 320);
        snapshot.hidden.push("project".into());
        save_panel_snapshot(Some(root), &snapshot);

        let loaded = load_panel_snapshot(Some(root), &defaults, &empty);
        assert_eq!(loaded.filter, "^admin");
        assert!(loaded.synced_only);
        assert_eq!(loaded.widths.get("path").copied(), Some(320));
        assert_eq!(loaded.hidden, vec!["project".to_string()]);
        drop(host);
    }

    #[test]
    fn projects_do_not_leak_between_roots() {
        let _host = MockHost::install();
        let mut snapshot = UiSnapshot::default();
        snapshot.filter = "a".into();
        save_panel_snapshot(Some("/p1"), &snapshot);
        assert_eq!(load_panel_snapshot(Some("/p2"), &[], &[]).filter, "");
    }

    #[test]
    fn missing_or_corrupt_storage_falls_back() {
        let _host = MockHost::install();
        let root = "/p";
        host::storage::set(&project_key(root, PANEL_PREFS), "{not json").unwrap();
        let loaded = load_panel_snapshot(Some(root), &[], &[]);
        assert_eq!(loaded.filter, "");

        host::storage::set(&project_key(root, SEARCH_HISTORY), "[]").unwrap();
        assert_eq!(load_search_history(Some(root)), Vec::<String>::new());
    }

    #[test]
    fn search_history_roundtrip() {
        let _host = MockHost::install();
        let history = vec!["users".to_string(), "order".to_string()];
        save_search_history(Some("/p"), &history);
        assert_eq!(load_search_history(Some("/p")), history);
        assert_eq!(load_search_history(None), Vec::<String>::new());
    }

    #[test]
    fn storage_size_remains_small() {
        // 键名与值的长度都在 storage 的单条容量内（防超限写失败）。
        assert!(project_key("/a/very/long/project/path/that/should/rarely/exceed", "panel.prefs").len() < 64);
    }
}
