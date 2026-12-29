//! 视图层入口：把旧 IntelliJ 插件的工具窗口（`myhope-panel`）与全局搜索（`myhope-search`）
//! 移植为 OpenIDEA 的 Html-body view。
//!
//! 职责边界：
//! - [assets]：内嵌 CSS/JS 常量与文档组装；
//! - [data]：读工程源码 → [ScanResult] 的装配（纯函数部分可测）；
//! - [panel]/[search]：表格行/搜索页的纯函数（过滤、排序、格式化、高亮、复制文本）；
//! - [protocol]：页面 `<->` Rust 的消息协议；
//! - [store]：列布局/搜索历史等「按工程」持久化；
//! - 本文件：状态持有与 `Views` 分发，是唯一的可变入口。
//!
//! 页面 JS 只上报操作意图，跨帧数据（刷新后的状态、复制提示、搜索结果）通过
//! `host::post_view_message` 回推，避免 `refresh_view` 重载 frame 丢失输入焦点。

pub mod assets;
pub mod data;
pub mod i18n;
pub mod panel;
pub mod protocol;
pub mod search;
pub mod store;

use std::collections::BTreeMap;

use openidea_plugin::{
    Appearance, Error, Invocation, NotificationLevel,
    host,
    views::{Body, View, ViewEvent, Viewport, Views},
};
use serde::Serialize;

use crate::spring::parser::{ControllerGroup, SpringEndpoint};
use crate::sync::model::SyncStatus;
use crate::views::data::{ScanResult, SourceLocation};
use crate::views::panel::{CopyKind, build_copy_text, build_panel_rows, endpoint_key, status_str, COLUMNS};
use crate::views::protocol::{ClientMessage, SortSnapshot, UiSnapshot};
use crate::views::search::{SearchHit, SearchOptions, SEARCH_PAGE_SIZE, search_scan};

/// 工具窗口面板的 view id（plugin.toml `[[contributes.views]]`）。
pub const PANEL_VIEW: &str = "myhope-panel";
/// 全局搜索的 view id。
pub const SEARCH_VIEW: &str = "myhope-search";

/// 工具窗口初始状态文案与其状态。
#[derive(Debug)]
struct PanelRuntime {
    snapshot: UiSnapshot,
}

impl Default for PanelRuntime {
    fn default() -> Self {
        Self { snapshot: UiSnapshot::default() }
    }
}

/// 搜索视图运行时状态。
#[derive(Debug)]
struct SearchRuntime {
    query: String,
    options: SearchOptions,
    hits: Vec<SearchHit>,
    shown: usize,
    history: Vec<String>,
    cursor: usize,
}

impl Default for SearchRuntime {
    fn default() -> Self {
        Self {
            query: String::new(),
            options: SearchOptions::default(),
            hits: Vec::new(),
            shown: 0,
            history: Vec::new(),
            cursor: 0,
        }
    }
}

/// 视图层状态（main 的 views 字段）。
#[derive(Debug)]
pub struct MyHopeViews {
    /// 当前工程的根路径（扫描缓存归属）。
    project_root: String,
    /// 模块目录（含构建文件的项目子目录）。
    module_dirs: Vec<String>,
    /// 工程名（未命中任何模块目录时的兜底模块名）。
    default_module: String,
    /// 扫描缓存；`None` 表示尚未扫描。
    scan: Option<ScanResult>,
    /// 服务端口（从 application.yml 解析出的地址前缀）。
    port: u16,
    /// 面板状态栏文案。
    panel_status: String,
    panel: PanelRuntime,
    search: SearchRuntime,
    /// 上次扫描的错误（用于刷新失败提示）。
    last_scan_error: Option<String>,
}

impl Default for MyHopeViews {
    fn default() -> Self {
        Self {
            project_root: String::new(),
            module_dirs: Vec::new(),
            default_module: "project".to_string(),
            scan: None,
            port: panel::DEFAULT_PORT,
            panel_status: String::new(),
            panel: PanelRuntime::default(),
            search: SearchRuntime::default(),
            last_scan_error: None,
        }
    }
}

impl MyHopeViews {
    /// 当前语言文案。
    fn labels(&self) -> i18n::Labels {
        i18n::labels(&crate::settings::language())
    }

    /// 当前深浅色。
    fn theme() -> &'static str {
        match host::appearance() {
            Appearance::Dark => "dark",
            Appearance::Light => "light",
        }
    }

    /// 确保在当前工程下已完成扫描（工程变了则重新扫描并从 storage 装载偏好）。
    fn ensure_scan(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let Some(project) = ctx.project() else {
            self.panel_status = self.labels().no_project.to_string();
            return Ok(());
        };
        let root = project.root()?;
        if self.scan.is_some() && self.project_root == root {
            return Ok(());
        }
        self.scan_project(&project, &root)
    }

    /// 实际执行一次扫描（刷新也会调用）。扫描是 host 调用，不静默吞错。
    fn scan_project(&mut self, project: &openidea_plugin::host::Project, root: &str) -> Result<(), Error> {
        let dirs = data::module_dirs(project)?;
        let default_module = data::project_name(root);
        let scan = data::scan_project(project, &dirs, &default_module)?;
        let port = data::resolve_port(project).unwrap_or(panel::DEFAULT_PORT);

        let root_changed = self.project_root.is_empty() || self.project_root != root;
        self.project_root = root.to_string();
        self.module_dirs = dirs;
        self.default_module = default_module;
        self.scan = Some(scan);
        self.port = port;
        self.last_scan_error = None;

        if root_changed {
            let default_widths: Vec<(String, u32)> =
                COLUMNS.iter().map(|c| (c.id.to_string(), c.default_width)).collect();
            self.panel.snapshot = store::load_panel_snapshot(Some(root), &[], &default_widths);
            self.search.history = store::load_search_history(Some(root));
            self.search.cursor = 0;
        }
        self.refresh_panel_status();
        Ok(())
    }

    /// 用当前扫描结果刷新面板状态栏文案（未扫描时置「就绪」）。
    fn refresh_panel_status(&mut self) {
        let labels = self.labels();
        let Some(scan) = self.scan.as_ref() else {
            self.panel_status = labels.status_ready.to_string();
            return;
        };
        let modules = scan.modules().join(", ");
        self.panel_status = i18n::Labels::format(
            labels.status_scan_result,
            &[&scan.endpoint_count().to_string(), &scan.groups.len().to_string(), &modules],
        );
    }

    /// 以面板缓存状态（含 storage 偏好）渲染工具窗口。
    fn render_panel(&mut self, ctx: &Invocation) -> Result<View, Error> {
        self.ensure_scan(ctx)?;
        let labels = self.labels();
        let boot = self.panel_boot_json()?;
        Ok(View::new(Body::Html(assets::panel_document(&boot, &labels, Self::theme()))))
    }

    /// 渲染全局搜索视图（初始帧只有空列表与搜索框）。
    fn render_search(&self) -> Result<View, Error> {
        let labels = self.labels();
        let boot = serde_json::to_string(&SearchBootLabels {
            search_type_to_search: labels.search_type_to_search,
            search_no_match: labels.search_no_match,
            search_load_more: labels.search_load_more,
            search_history_hint: labels.search_history_hint,
            search_navigate_hint: labels.search_navigate_hint,
        })
        .map_err(|e| format!("serialize search labels: {e}"))?;
        Ok(View::new(Body::Html(assets::search_document(&boot, &labels, Self::theme()))))
    }

    /// 面板初始数据：行、列定义、已持久化的列布局/项目选择、状态栏与文案。
    fn panel_boot_json(&self) -> Result<String, Error> {
        let labels = self.labels();
        let scan = self.scan.as_ref().ok_or_else(|| Error::from("no scan yet"))?;
        let rows = build_panel_rows(scan, &self.endpoint_statuses());
        let modules = scan.modules();
        let boot = PanelBoot {
            rows: rows.iter().map(|r| RowPayload {
                key: &r.key,
                index: r.index,
                path: &r.path,
                desc: r.description.as_deref().unwrap_or(""),
                method: &r.method,
                controller: &r.controller,
                api_tag: r.api_tag.as_deref().unwrap_or(""),
                params: &r.params,
                project: &r.project,
                status: status_str(r.status),
            }).collect(),
            columns: COLUMNS.iter().map(|c| ColumnPayload {
                id: c.id,
                title: column_title(&labels, c.id),
                toggleable: c.toggleable,
                width: c.default_width,
            }).collect(),
            selected_projects: &self.panel.snapshot.projects,
            projects: &modules,
            hidden: &self.panel.snapshot.hidden,
            widths: &self.panel.snapshot.widths,
            checked: &self.panel.snapshot.checked,
            selected_key: self.panel.snapshot.selected_key.as_deref().unwrap_or(""),
            filter: &self.panel.snapshot.filter,
            synced_only: self.panel.snapshot.synced_only,
            sort: self.panel.snapshot.sort,
            status: &self.panel_status,
            labels: PanelBootLabels {
                column_path: labels.column_path,
                column_check: labels.column_check,
                column_index: labels.column_index,
                column_controller: labels.column_controller,
                column_method: labels.column_method,
                column_parameters: labels.column_parameters,
                column_project: labels.column_project,
                project_button_all: labels.project_button_all,
                button_stats_format: labels.button_stats_format,
                ctx_copy_url: labels.ctx_copy_url,
                ctx_copy_path: labels.ctx_copy_path,
                ctx_copy_curl: labels.ctx_copy_curl,
                ctx_copy_json: labels.ctx_copy_json,
                filter_no_match: labels.filter_no_match,
                status_ready: labels.status_ready,
            },
        };
        serde_json::to_string(&boot).map_err(|e| Error::from(format!("serialize panel boot: {e}")))
    }

    /// 端点状态表（当前未接服务层，恒为空 = 全部未同步；[`build_panel_rows`] 兜底 UNSYNCED）。
    fn endpoint_statuses(&self) -> BTreeMap<String, SyncStatus> {
        BTreeMap::new()
    }

    /// 按端点内存键查找 (group, endpoint)。
    fn find_endpoint(&self, key: &str) -> Option<(&ControllerGroup, &SpringEndpoint)> {
        let scan = self.scan.as_ref()?;
        for group in &scan.groups {
            for endpoint in &group.endpoints {
                if endpoint_key(group, endpoint) == key {
                    return Some((group, endpoint));
                }
            }
        }
        None
    }

    /// 端点内存键 → 源码位置（双击/回车跳转）。
    fn endpoint_location(&self, key: &str) -> Option<SourceLocation> {
        let scan = self.scan.as_ref()?;
        let (group, endpoint) = self.find_endpoint(key)?;
        scan.location(&group.controller_qualified_name, &endpoint.method_name).cloned()
    }

    /// 打开源码位置（0 基行号；列 0）。
    fn open_source(&self, key: &str) -> Result<(), Error> {
        let location = self.endpoint_location(key);
        let Some(location) = location else {
            let labels = self.labels();
            let message = i18n::Labels::format(labels.navigate_failed, &[key]);
            host::notify(NotificationLevel::Warning, "MyHope Sync", &message);
            return Ok(());
        };
        host::open_location(&location.path, location.line, 0)?;
        Ok(())
    }

    /// 复制文本到剪贴板并回推提示到面板。
    fn copy_text(&self, text: &str) -> Result<(), Error> {
        host::copy_to_clipboard(text).map_err(|e| {
            let labels = self.labels();
            host::notify(
                NotificationLevel::Error,
                "MyHope Sync",
                &i18n::Labels::format(labels.copy_failed, &[&e.to_string()]),
            );
            e
        })?;
        let labels = self.labels();
        let msg = serde_json::json!({ "op": "toast", "text": labels.copied });
        let _ = host::post_view_message(PANEL_VIEW, &msg.to_string());
        Ok(())
    }

    // ---- 面板消息 ----

    fn handle_panel(&mut self, message: ClientMessage, ctx: &Invocation) -> Result<(), Error> {
        match message {
            ClientMessage::Ready => self.ensure_scan(ctx),
            ClientMessage::State { state } => {
                self.panel.snapshot = state;
                let root = self.project_root.clone();
                store::save_panel_snapshot(Some(&root), &self.panel.snapshot);
                Ok(())
            }
            ClientMessage::Copy { text } => self.copy_text(&text),
            ClientMessage::CopyEndpoint { key, kind } => {
                let labels = self.labels();
                let Some(kind) = CopyKind::from_str(&kind) else {
                    host::notify(NotificationLevel::Warning, "MyHope Sync", &format!("unknown copy kind: {kind}"));
                    return Ok(());
                };
                let Some((_group, endpoint)) = self.find_endpoint(&key) else {
                    host::notify(NotificationLevel::Warning, "MyHope Sync", &labels.navigate_failed.replace("{0}", &key));
                    return Ok(());
                };
                match build_copy_text(kind, endpoint, self.port) {
                    Ok(text) => self.copy_text(&text),
                    Err(reason) => {
                        let message = i18n::Labels::format(labels.copy_failed, &[&reason]);
                        host::notify(NotificationLevel::Error, "MyHope Sync", &message);
                        Ok(())
                    }
                }
            }
            ClientMessage::Activate { key } => self.open_source(&key),
            ClientMessage::Refresh { projects } => {
                if !projects.is_empty() {
                    self.panel.snapshot.projects = projects;
                }
                let Some(project) = ctx.project() else {
                    return Ok(());
                };
                let root = project.root()?;
                match self.scan_project(&project, &root) {
                    Ok(()) => {
                        host::refresh_view(PANEL_VIEW);
                        Ok(())
                    }
                    Err(e) => {
                        self.last_scan_error = Some(e.to_string());
                        host::notify(NotificationLevel::Error, "MyHope Sync", &e.to_string());
                        Ok(())
                    }
                }
            }
            ClientMessage::SyncSelected | ClientMessage::CheckSync | ClientMessage::Export => {
                let labels = self.labels();
                host::notify(NotificationLevel::Info, "MyHope Sync", labels.service_pending);
                Ok(())
            }
            ClientMessage::Settings => {
                let labels = self.labels();
                host::notify(NotificationLevel::Info, "MyHope Sync", labels.service_pending);
                Ok(())
            }
            // 搜索类消息不应到达面板，忽略即可。
            ClientMessage::Search { .. }
            | ClientMessage::More
            | ClientMessage::History { .. } => Ok(()),
        }
    }

    // ---- 搜索消息 ----

    fn handle_search(&mut self, message: ClientMessage, ctx: &Invocation) -> Result<(), Error> {
        match message {
            ClientMessage::Search { query, case_sensitive, word_match, ignore_order, module_only } => {
                self.ensure_scan(ctx)?;
                let labels = self.labels();
                let Some(scan) = self.scan.as_ref() else {
                    host::notify(NotificationLevel::Warning, "MyHope Sync", labels.no_project);
                    return Ok(());
                };
                let module_name = if module_only {
                    let path = ctx.editor().map(|editor| editor.path());
                    data::module_of_editor(path.as_deref(), &self.module_dirs, &self.default_module)
                } else {
                    None
                };
                if module_only && module_name.is_none() {
                    host::notify(NotificationLevel::Warning, "MyHope Sync", labels.search_no_module);
                    self.search.hits = Vec::new();
                    self.search.shown = 0;
                    self.post_results(Vec::new(), 0, 0, false, false)?;
                    return Ok(());
                }
                self.search.options = SearchOptions { case_sensitive, word_match, ignore_order, module_name };
                self.search.query = query.clone();
                let hits = search_scan(scan, &query, &self.search.options);
                crate::views::search::record_history(&mut self.search.history, &query);
                self.search.cursor = 0;
                let root = self.project_root.clone();
                store::save_search_history(Some(&root), &self.search.history);

                self.search.hits = hits;
                let total = self.search.hits.len();
                let shown = total.min(SEARCH_PAGE_SIZE);
                self.search.shown = shown;
                let page: Vec<SearchHit> = self.search.hits[..shown].to_vec();
                self.post_results(page, shown, total, shown < total, false)
            }
            ClientMessage::More => {
                let total = self.search.hits.len();
                if self.search.shown >= total {
                    return Ok(());
                }
                let end = (self.search.shown + SEARCH_PAGE_SIZE).min(total);
                let page: Vec<SearchHit> = self.search.hits[self.search.shown..end].to_vec();
                self.search.shown = end;
                self.post_results(page, end, total, end < total, true)
            }
            ClientMessage::History { forward } => {
                if self.search.history.is_empty() {
                    return Ok(());
                }
                let n = self.search.history.len();
                if forward {
                    self.search.cursor = (self.search.cursor + 1).min(n - 1);
                } else {
                    self.search.cursor = self.search.cursor.saturating_sub(1);
                }
                let query = self.search.history[self.search.cursor].clone();
                self.search.query = query.clone();
                let message = serde_json::json!({ "op": "query", "query": query });
                let _ = host::post_view_message(SEARCH_VIEW, &message.to_string());
                Ok(())
            }
            ClientMessage::Activate { key } => self.open_source(&key),
            // 面板类消息不应到达搜索视图，忽略即可。
            ClientMessage::Ready
            | ClientMessage::State { .. }
            | ClientMessage::Copy { .. }
            | ClientMessage::CopyEndpoint { .. }
            | ClientMessage::Refresh { .. }
            | ClientMessage::SyncSelected
            | ClientMessage::CheckSync
            | ClientMessage::Export
            | ClientMessage::Settings => Ok(()),
        }
    }

    /// 推送一页搜索结果到搜索视图（append 区分首屏/追加）。
    fn post_results(&self, hits: Vec<SearchHit>, shown: usize, total: usize, has_more: bool, append: bool) -> Result<(), Error> {
        let message = ResultsMessage {
            op: "results",
            hits: &hits,
            append,
            shown,
            total,
            has_more,
        };
        let json = serde_json::to_string(&message).map_err(|e| Error::from(format!("serialize results: {e}")))?;
        host::post_view_message(SEARCH_VIEW, &json)?;
        Ok(())
    }
}

/// 列标题（boot columns 的展示名）。
fn column_title<'a>(labels: &'a i18n::Labels, id: &'a str) -> &'a str {
    match id {
        "index" => labels.column_index,
        "check" => labels.column_check,
        "path" => labels.column_path,
        "controller" => labels.column_controller,
        "method" => labels.column_method,
        "parameters" => labels.column_parameters,
        "project" => labels.column_project,
        _ => id,
    }
}

impl Views for MyHopeViews {
    fn render(&mut self, view: &str, _viewport: Option<Viewport>, ctx: &Invocation) -> Result<View, Error> {
        match view {
            PANEL_VIEW => self.render_panel(ctx),
            SEARCH_VIEW => self.render_search(),
            other => Err(Error::from(format!("unknown view: {other}"))),
        }
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        // Html body 只产生 Message 事件；其余事件（原生控件）不处理。
        let ViewEvent::Message(text) = event else { return Ok(()) };
        let Some(message) = protocol::parse_client_message(&text) else {
            return Ok(());
        };
        match view {
            PANEL_VIEW => self.handle_panel(message, ctx),
            SEARCH_VIEW => self.handle_search(message, ctx),
            _ => Ok(()),
        }
    }
}

// ========================================================================
//  boot / 消息负载
// ========================================================================

/// 面板 boot 的一行。
#[derive(Serialize)]
struct RowPayload<'a> {
    key: &'a str,
    index: usize,
    path: &'a str,
    desc: &'a str,
    method: &'a str,
    controller: &'a str,
    #[serde(rename = "apiTag")]
    api_tag: &'a str,
    params: &'a str,
    project: &'a str,
    status: &'a str,
}

/// 面板 boot 的列定义。
#[derive(Serialize)]
struct ColumnPayload<'a> {
    id: &'a str,
    title: &'a str,
    toggleable: bool,
    width: u32,
}

/// 面板 boot 的文案（JS 直接读取的部分）。
#[derive(Serialize)]
struct PanelBootLabels<'a> {
    column_index: &'a str,
    column_check: &'a str,
    column_path: &'a str,
    column_controller: &'a str,
    column_method: &'a str,
    column_parameters: &'a str,
    column_project: &'a str,
    project_button_all: &'a str,
    button_stats_format: &'a str,
    ctx_copy_url: &'a str,
    ctx_copy_path: &'a str,
    ctx_copy_curl: &'a str,
    ctx_copy_json: &'a str,
    filter_no_match: &'a str,
    status_ready: &'a str,
}

/// 面板初始数据（注入 `window.__MYHOPE__`）。
#[derive(Serialize)]
struct PanelBoot<'a> {
    rows: Vec<RowPayload<'a>>,
    columns: Vec<ColumnPayload<'a>>,
    #[serde(rename = "selectedProjects")]
    selected_projects: &'a [String],
    projects: &'a [String],
    hidden: &'a [String],
    widths: &'a BTreeMap<String, u32>,
    checked: &'a [String],
    #[serde(rename = "selectedKey")]
    selected_key: &'a str,
    #[serde(rename = "syncedOnly")]
    synced_only: bool,
    filter: &'a str,
    sort: Option<SortSnapshot>,
    status: &'a str,
    labels: PanelBootLabels<'a>,
}

/// 搜索视图 boot 的文案。
#[derive(Serialize)]
struct SearchBootLabels<'a> {
    search_type_to_search: &'a str,
    search_no_match: &'a str,
    search_load_more: &'a str,
    search_history_hint: &'a str,
    search_navigate_hint: &'a str,
}

/// 推给搜索视图的一页结果消息。
#[derive(Serialize)]
struct ResultsMessage<'a> {
    op: &'static str,
    hits: &'a [SearchHit],
    #[serde(rename = "append")]
    append: bool,
    shown: usize,
    total: usize,
    #[serde(rename = "hasMore")]
    has_more: bool,
}

// ========================================================================
//  测试
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::views::Viewport;

    const USER_CONTROLLER: &str = r#"
package com.example.api;
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api/users")
public class UserController {
    @ApiOperation("用户列表")
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }
    @PostMapping("/create")
    public String create(@RequestBody CreateUserRequest req) { return null; }
}
"#;

    fn mock_project() -> MockHost {
        let host = MockHost::install();
        host.add_file(
            "web/src/main/java/com/example/api/UserController.java",
            USER_CONTROLLER,
        );
        host.add_file("web/pom.xml", "<project/>");
        host
    }

    #[test]
    fn renders_panel_with_boot_payload() {
        let _host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = _host.invocation();
        let view = views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 100 }), &invocation).unwrap();
        let Body::Html(html) = view.body else { panic!("expected Html body") };
        assert!(html.contains("toolbar"));
        assert!(html.contains("tablewrap"));
        assert!(html.contains("__MYHOPE__"));
        assert!(html.contains("/api/users/list"));
        assert!(html.contains("web"));
        // boot JSON 转义：源码里不含 `</script>` 泄漏
        assert!(!html.contains("</script><script"));
    }

    #[test]
    fn renders_search_with_labels() {
        let _host = mock_project();
        let mut views = MyHopeViews::default();
        let view = views.render(SEARCH_VIEW, None, &_host.invocation()).unwrap();
        let Body::Html(html) = view.body else { panic!("expected Html body") };
        assert!(html.contains("opt-module"));
        assert!(html.contains("opt-case"));
        assert!(html.contains("id=\"q\""));
        assert!(html.contains("__MYHOPE__"));
    }

    #[test]
    fn handle_refresh_scans_and_persists_state() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        // 先渲染触发扫描
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        assert!(views.scan.is_some());
        assert_eq!(views.scan.as_ref().unwrap().endpoint_count(), 2);

        // State 持久化
        views.handle_panel(ClientMessage::State { state: UiSnapshot { filter: "^x".into(), ..UiSnapshot::default() } }, &invocation).unwrap();
        assert_eq!(views.panel.snapshot.filter, "^x");

        // Refresh（MockHost 再渲染后数据仍在缓存上）
        views.handle_panel(ClientMessage::Refresh { projects: vec![] }, &invocation).unwrap();
        assert!(host.refreshed_views().contains(&PANEL_VIEW.to_string()));
        views.handle_panel(ClientMessage::Refresh { projects: vec!["web".to_string()] }, &invocation).unwrap();
        assert_eq!(views.panel.snapshot.projects, vec!["web".to_string()]);
    }

    #[test]
    fn copy_endpoint_action_uses_clipboard() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        // 找第一个端点 key
        let scan = views.scan.as_ref().unwrap();
        let group = &scan.groups[0];
        let ep = &group.endpoints[0];
        let key = endpoint_key(group, ep);
        views.handle_panel(ClientMessage::CopyEndpoint { key, kind: "path".into() }, &invocation).unwrap();
        assert_eq!(host.clipboard(), Some("/api/users/list".to_string()));
    }

    #[test]
    fn activate_opens_source_location() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        let scan = views.scan.as_ref().unwrap();
        let group = &scan.groups[0];
        let key = endpoint_key(group, &group.endpoints[0]);
        views.handle_panel(ClientMessage::Activate { key }, &invocation).unwrap();
        assert!(!host.opened_locations().is_empty());
        let (path, _line, _col) = host.opened_locations()[0].clone();
        assert!(path.ends_with("UserController.java"));
    }

    #[test]
    fn search_flow_posts_paginated_results() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        views.handle_search(
            ClientMessage::Search { query: "list".into(), case_sensitive: false, word_match: false, ignore_order: true, module_only: false },
            &invocation,
        ).unwrap();
        let messages = host.view_messages();
        let results = messages.iter().find(|(view, _)| view == SEARCH_VIEW);
        let (_, json) = results.expect("results posted");
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(value["op"], "results");
        assert_eq!(value["total"], 1);
        assert_eq!(value["hits"][0]["http_method"], "GET");
    }

    #[test]
    fn history_posts_query_back() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_search(
            ClientMessage::Search { query: "users".into(), case_sensitive: false, word_match: false, ignore_order: true, module_only: false },
            &invocation,
        ).unwrap();
        views.handle_search(
            ClientMessage::Search { query: "list".into(), case_sensitive: false, word_match: false, ignore_order: true, module_only: false },
            &invocation,
        ).unwrap();
        views.handle_search(ClientMessage::History { forward: true }, &invocation).unwrap();
        let messages = host.view_messages();
        let query_msg = messages
            .iter()
            .rev()
            .find(|(view, m)| view == SEARCH_VIEW && m.contains("\"op\":\"query\""))
            .map(|(_, m)| m.clone())
            .expect("query posted");
        let value: serde_json::Value = serde_json::from_str(&query_msg).unwrap();
        assert_eq!(value["query"], "users");
    }

    #[test]
    fn module_only_without_editor_notifies_and_clears() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        // 未打开编辑器
        views.handle_search(
            ClientMessage::Search { query: "list".into(), case_sensitive: false, word_match: false, ignore_order: true, module_only: true },
            &invocation,
        ).unwrap();
        let messages = host.view_messages();
        let results = messages.iter().find(|(view, _)| view == SEARCH_VIEW);
        let (_, json) = results.expect("results posted");
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(value["total"], 0);
    }

    #[test]
    fn unknown_view_and_non_message_are_ignored() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        assert!(views.render("nope", None, &invocation).is_err());
        views.handle("nope", ViewEvent::Button("x".into()), &invocation).unwrap();
    }
}
