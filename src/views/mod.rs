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

use std::collections::{BTreeMap, BTreeSet};

use openidea_plugin::{
    Appearance, Error, FileDialog, FileFilter, Invocation, NotificationLevel, PickItem, PickPage,
    host,
    views::{Body, View, ViewEvent, Viewport, Views},
};
use serde::Serialize;

use crate::settings;
use crate::myhope::client::log_info;
use crate::spring::parser::{ControllerGroup, SpringEndpoint};
use crate::sync::bridge;
use crate::sync::model::SyncStatus;
use crate::sync::service::{self, SyncService};
use crate::views::data::{ScanResult, SourceLocation};
use crate::views::panel::{CopyKind, build_copy_text, build_panel_rows, endpoint_key, status_str, COLUMNS};
use crate::views::protocol::{ClientMessage, SortSnapshot, UiSnapshot};
use crate::views::search::{SearchHit, SearchOptions, SEARCH_PAGE_SIZE, search_scan};

/// 工具窗口面板的 view id（plugin.toml `[[contributes.views]]`）。
pub const PANEL_VIEW: &str = "myhope-panel";
/// 全局搜索的 view id。
pub const SEARCH_VIEW: &str = "myhope-search";

/// 浮动端点搜索（`pick_search`）的分页大小与初始建议数量。
const PICK_SEARCH_PAGE: usize = 50;
const PICK_SEARCH_INITIAL: usize = 50;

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
    /// 最近一次「检查同步」的端点状态表（键=端点内存键）。
    statuses: BTreeMap<String, SyncStatus>,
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
            statuses: BTreeMap::new(),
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
    ///
    /// 返回是否真的发生了（重）扫描：视图页初次加载发 `ready` 后需要据此决定是否刷新
    /// （避免「ready → 刷新 → 页面重载 → 再 ready」的刷新循环）。
    fn ensure_scan(&mut self, ctx: &Invocation) -> Result<bool, Error> {
        let Some(project) = ctx.project() else {
            self.panel_status = self.labels().no_project.to_string();
            return Ok(false);
        };
        let root = project.root()?;
        if self.scan.is_some() && self.project_root == root {
            return Ok(false);
        }
        self.scan_project(&project, &root)?;
        Ok(true)
    }

    /// 实际执行一次扫描（刷新也会调用）。扫描是 host 调用，不静默吞错。
    ///
    /// 扫描要读整个工程并做纯 wasm 解析，属于重活：用 [host::begin_task] 把当前调用的
    /// CPU/fuel 预算从 5s（5e9 fuel）扩到 60s，避免在视图渲染 / 页面消息 / 事件回调里
    /// 因超预算被宿主中止（曾导致「exceeded its CPU budget」）。
    fn scan_project(&mut self, project: &openidea_plugin::host::Project, root: &str) -> Result<(), Error> {
        let _task = host::begin_task("MyHope Sync: 扫描接口", false);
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
        let modules = data::status_modules_summary(&scan.modules(), 3);
        self.panel_status = i18n::Labels::format(
            labels.status_scan_result,
            &[&scan.endpoint_count().to_string(), &scan.groups.len().to_string(), &modules],
        );
    }

    /// 以面板缓存状态（含 storage 偏好）渲染工具窗口。
    ///
    /// 这里**不做扫描**：扫描会读整个工程并做纯 wasm 解析，把它放进视图渲染调用会让
    /// 单次调用超 CPU/fuel 预算崩溃。未扫描时渲染空态帧，由页面加载发 `ready` 消息触发
    /// 扫描（[`ensure_scan`] 在 60s 任务预算内执行），完成后再刷新出数据帧。
    fn render_panel(&mut self, _ctx: &Invocation) -> Result<View, Error> {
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
    ///
    /// 未扫描（尚未触发/扫描进行中）时行集为空，状态栏按当前面板状态文案展示
    /// （就绪/无工程/上次失败），页面随即发 `ready` 触发扫描。
    fn panel_boot_json(&self) -> Result<String, Error> {
        let labels = self.labels();
        let rows = match self.scan.as_ref() {
            Some(scan) => build_panel_rows(scan, self.endpoint_statuses()),
            None => Vec::new(),
        };
        let modules = self.scan.as_ref().map(|s| s.modules()).unwrap_or_default();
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
                project_all: labels.project_all,
                project_single: labels.project_single,
                project_multi: labels.project_multi,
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

    /// 端点状态表（最近一次「检查同步」的结果；空=全部未同步，[`build_panel_rows`] 兜底 UNSYNCED）。
    fn endpoint_statuses(&self) -> &BTreeMap<String, SyncStatus> {
        &self.statuses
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

    /// 复制文本到剪贴板。成功静默（对齐旧 IntelliJ 插件：复制不弹通知/提示），失败弹错误通知。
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
        Ok(())
    }

    // ---- 面板消息 ----

    fn handle_panel(&mut self, message: ClientMessage, ctx: &Invocation) -> Result<(), Error> {
        match message {
            // 页面加载完成：未扫描则触发扫描（60s 任务预算），完成后刷出数据帧。
            ClientMessage::Ready => {
                match self.ensure_scan(ctx) {
                    Ok(true) => host::refresh_view(PANEL_VIEW),
                    Ok(false) => {} // 已有同工程扫描，无需刷新（避免循环）
                    Err(e) => {
                        let labels = self.labels();
                        self.last_scan_error = Some(e.to_string());
                        self.panel_status =
                            i18n::Labels::format(labels.status_scan_failed, &[&e.to_string()]);
                        host::refresh_view(PANEL_VIEW);
                    }
                }
                Ok(())
            }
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
            ClientMessage::SyncSelected => self.sync_checked_endpoints(),
            ClientMessage::CheckSync => self.check_scan_statuses(),
            ClientMessage::Export => self.export_to_csv(ctx),
            // 打开 OpenIDEA 插件设置页（schema 生成：serverUrl/语言/日志/子目录/autoPR/PR 分支；
            // 密钥在 IDE 凭据，同步目标走「目标」按钮）。
            ClientMessage::Settings => {
                host::open_settings(None)?;
                Ok(())
            }
            // 搜索类消息不应到达面板，忽略即可。
            ClientMessage::Search { .. }
            | ClientMessage::More
            | ClientMessage::History { .. } => Ok(()),
        }
    }

    // ---- 同步 / 检查 / 导出 / 目标选择（接入服务层） ----

    /// 面板进度/结果 toast（回推到页面，不刷新 frame）。
    fn toast(&self, text: &str) -> Result<(), Error> {
        let message = serde_json::json!({ "op": "toast", "text": text });
        host::post_view_message(PANEL_VIEW, &message.to_string())?;
        Ok(())
    }

    /// 同步用的工程名（分支默认名 / PR 标题回落）。
    fn project_name_for_sync(&self) -> String {
        if !self.default_module.trim().is_empty() {
            return self.default_module.clone();
        }
        self.project_root
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("project")
            .to_string()
    }

    /// 当前选择的目标集合 id（空=根级）。
    fn current_target_collection() -> Option<String> {
        let saved = crate::settings::project_target_collection_id();
        if saved.is_empty() {
            None
        } else {
            Some(saved)
        }
    }

    /// 面板「同步选中」：把勾选端点经桥接送入 [SyncService] 增量同步，并刷新状态。
    fn sync_checked_endpoints(&mut self) -> Result<(), Error> {
        let (model_groups, checked) = {
            let scan = self.scan.as_ref().ok_or_else(|| Error::from("尚未扫描，无法同步"))?;
            let checked: BTreeSet<String> = self.panel.snapshot.checked.iter().cloned().collect();
            if checked.is_empty() {
                self.toast("未勾选任何端点，无法同步")?;
                return Ok(());
            }
            let filtered = bridge::filter_groups_by_keys(&scan.groups, &checked);
            if filtered.is_empty() {
                self.toast("勾选的端点已不在扫描结果中，请先刷新")?;
                return Ok(());
            }
            (bridge::controller_groups(&filtered), checked)
        };

        // 对齐旧插件：同步前先选择同步目标（工作空间/分支），用户取消则中止同步。
        if !self.choose_sync_target()? {
            return Ok(());
        }
        let target = Self::current_target_collection();

        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        let project_name = self.project_name_for_sync();
        let mut svc = SyncService::new(&mut client, &project_name);
        let result = svc.sync_to_myhope(&model_groups, target.as_deref());

        if svc.binding_lost {
            // 绑定被顶掉：sync_to_myhope 内部已调 notify_binding_lost 弹通知（含重绑按钮），
            // 这里只清状态，避免重复通知。
            self.statuses.clear();
            return Ok(());
        }

        let summary = format!(
            "同步完成：成功 {}，失败 {}（集合 +{}，请求 +{} / 更新 {}）{}",
            result.success,
            result.failed,
            result.collections_created,
            result.requests_created,
            result.requests_updated,
            if result.pr_created { "；PR 已创建" } else { "" },
        );
        if result.errors.is_empty() {
            for key in &checked {
                self.statuses.insert(key.clone(), SyncStatus::SYNCED);
            }
            self.toast(&summary)?;
        } else {
            self.toast(&format!("{summary}：{}", result.errors.join("；")))?;
        }
        host::refresh_view(PANEL_VIEW);
        Ok(())
    }

    /// 面板「检查同步」：只读比对服务端快照，填充各端点状态列。
    fn check_scan_statuses(&mut self) -> Result<(), Error> {
        let model_groups = {
            let scan = self.scan.as_ref().ok_or_else(|| Error::from("尚未扫描，无法检查"))?;
            bridge::controller_groups(&scan.groups)
        };
        if model_groups.is_empty() || model_groups.iter().all(|g| g.endpoints.is_empty()) {
            self.toast("没有可检查的端点")?;
            return Ok(());
        }
        let target = Self::current_target_collection();

        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        let project_name = self.project_name_for_sync();
        let mut svc = SyncService::new(&mut client, &project_name);
        match svc.check_sync_statuses(&model_groups, target.as_deref()) {
            Ok(statuses) => {
                let synced = statuses
                    .values()
                    .filter(|s| **s == SyncStatus::SYNCED)
                    .count();
                let modified = statuses
                    .values()
                    .filter(|s| **s == SyncStatus::MODIFIED)
                    .count();
                let unsynced = statuses
                    .values()
                    .filter(|s| **s == SyncStatus::UNSYNCED)
                    .count();
                self.statuses = statuses;
                host::refresh_view(PANEL_VIEW);
                self.toast(&format!(
                    "检查完成：已同步 {synced}，已修改 {modified}，未同步 {unsynced}"
                ))?;
                Ok(())
            }
            Err(e) => {
                host::notify(NotificationLevel::Error, "MyHope Sync", &e);
                Ok(())
            }
        }
    }

    /// 面板「导出 CSV」：基于当前扫描与状态生成 CSV（UTF-8 BOM），弹保存框写入工程。
    fn export_to_csv(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let rows = {
            let Some(scan) = self.scan.as_ref() else {
                self.toast("尚未扫描，无法导出")?;
                return Ok(());
            };
            build_panel_rows(scan, &self.statuses)
        };
        if rows.is_empty() {
            self.toast("没有可导出的数据")?;
            return Ok(());
        }
        let csv = build_csv(&rows);
        let project = match ctx.project() {
            Some(p) => p,
            None => {
                host::notify(NotificationLevel::Warning, "MyHope Sync", "未打开工程，无法导出文件");
                return Ok(());
            }
        };
        let dialog = FileDialog {
            save: true,
            name: Some("myhope-endpoints.csv".to_string()),
            filters: vec![FileFilter {
                name: "CSV".to_string(),
                extensions: vec!["csv".to_string()],
            }],
        };
        let Some(path) = host::pick_file("导出端点 CSV", &dialog)? else {
            return Ok(()); // 用户取消
        };
        project.write_file(&path, &csv)?;
        let file_name = path.rsplit('/').next().unwrap_or(&path);
        self.toast(&format!("已导出 {} 条到 {file_name}", rows.len()))?;
        Ok(())
    }

    /// 选择同步目标（工作空间/分支）：对齐旧插件，同步前先让用户选目标。
    /// 返回是否确认了目标（用户在任意一个选择处取消 → `false`，调用方应中止同步）。
    pub fn choose_sync_target(&mut self) -> Result<bool, Error> {
        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        let (acc, app) =
            service::resolve_client_binding(&mut client).map_err(Error::from)?;

        // 第一步：选工作空间
        let workspaces = client
            .list_workspaces(&acc, &app)
            .map_err(|e| Error::from(format!("获取工作空间失败: {}", e.message)))?;
        if workspaces.is_empty() {
            return Err(Error::from("没有可用工作空间"));
        }
        let ws_items: Vec<PickItem> = workspaces
            .iter()
            .map(|w| PickItem {
                key: w.id.clone(),
                label: w.name.clone(),
                description: if w.is_default { Some("默认".to_string()) } else { None },
            })
            .collect();
        let Some(workspace_id) = host::pick("选择同步工作空间", &ws_items)? else {
            return Ok(false); // 取消
        };
        settings::set_project_workspace_id(&workspace_id);

        // 第二步：选分支
        let branches = client
            .list_branches(&acc, &app, 1, 50)
            .map_err(|e| Error::from(format!("获取分支失败: {}", e.message)))?;
        if branches.is_empty() {
            // 无分支：允许继续，执行同步时会自动创建
            return Ok(true);
        }
        let br_items: Vec<PickItem> = branches
            .iter()
            .map(|b| PickItem {
                key: b.id.clone(),
                label: b.name.clone(),
                description: if b.is_primary { Some("主分支".to_string()) } else { None },
            })
            .collect();
        let Some(branch_id) = host::pick("选择同步分支", &br_items)? else {
            return Ok(false);
        };
        if let Some(b) = branches.iter().find(|b| b.id == branch_id) {
            settings::set_project_branch_id(&branch_id);
            settings::set_project_branch_name(&b.name);
        }
        Ok(true)
    }

    /// 验证 API Token 并建立/恢复绑定（对齐旧插件设置面板的「验证并连接」按钮）。
    ///
    /// 构造 client → tokenInfo（已绑定则恢复绑定）→ 未绑定则 bindMyHope → 写回绑定。
    /// 成功弹 Info 通知（含 access_instance_id / user_app_id），失败弹 Error 通知（真实原因，
    /// 如 Token 无效 401、服务端不可达等），绝不静默吞错。页面动作按钮先应用当前设置再调用。
    pub fn verify_connection(&self) -> Result<(), Error> {
        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        match service::resolve_client_binding(&mut client) {
            Ok((acc, app)) => {
                let message = format!("连接成功：access_instance_id={acc}, user_app_id={app}");
                log_info(&message);
                host::notify(NotificationLevel::Info, "MyHope Sync", &message);
                Ok(())
            }
            Err(e) => {
                // 不要静默吞错：把真实连接/鉴权失败告知用户
                host::notify(NotificationLevel::Error, "MyHope Sync", &e);
                Ok(())
            }
        }
    }

    /// 编辑器上下文菜单的「复制」命令：由光标定位到所在方法，输出对应文本到剪贴板。
    ///
    /// 光标不在任何扫描到的方法内（如类声明之前、非本工程文件、未扫描）时返回错误，
    /// 由命令层如实告知用户。
    pub fn copy_at_editor(&mut self, ctx: &Invocation, kind: CopyKind) -> Result<(), Error> {
        let Some(editor) = ctx.editor() else {
            return Err(Error::from("没有打开文件，无法定位端点"));
        };
        let path = editor.path();
        let selections = editor.selections()?;
        let Some(selection) = selections.first() else {
            return Err(Error::from("没有可用的光标位置"));
        };
        let cursor_line = selection.start.line;

        // 需要扫描数据才能定位光标所在方法；扫描在 60s 任务预算内执行。
        let _ = self.ensure_scan(ctx)?;
        let Some(scan) = self.scan.as_ref() else {
            return Err(Error::from("尚未扫描工程，无法定位端点"));
        };
        let Some((_, endpoint)) = data::endpoint_at_cursor(scan, &path, cursor_line) else {
            return Err(Error::from(format!(
                "光标不在 Spring 方法内（{} 第 {} 行）",
                path, cursor_line
            )));
        };
        let text = panel::build_copy_text(kind, endpoint, self.port).map_err(Error::from)?;
        // 复制成功静默（对齐旧插件：不弹通知），失败由调用链抛错。
        host::copy_to_clipboard(&text)?;
        Ok(())
    }

    /// 对应「文件保存/内容变化」事件：重新扫描工程并刷新两个视图。
    ///
    /// 由 [crate::Main] 的事件挂在 `activate` 订阅的 FileSaved/FilesChanged 后调用。
    pub fn refresh_after_project_change(&mut self, ctx: &Invocation) -> Result<(), Error> {
        if let Some(project) = ctx.project() {
            let root = project.root()?;
            self.scan_project(&project, &root)?;
        }
        host::refresh_view(PANEL_VIEW);
        host::refresh_view(SEARCH_VIEW);
        Ok(())
    }

    fn handle_search(&mut self, message: ClientMessage, ctx: &Invocation) -> Result<(), Error> {
        match message {
            ClientMessage::Search { query, case_sensitive, word_match, ignore_order, module_only } => {
                let _ = self.ensure_scan(ctx)?;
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
                // 空查询返回全部端点作初始建议（双 Shift 式打开即可浏览）；非空走过滤。
                let hits = if query.trim().is_empty() {
                    search::initial_suggestions(scan)
                } else {
                    search_scan(scan, &query, &self.search.options)
                };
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

    /// 浮动端点搜索（OpenIDEA 原生 `pick_search` 浮层弹窗）。
    ///
    /// Ctrl+\ 触发的「接口搜索」：在编辑器上方弹出原生可搜索选择器，输入即过滤、
    /// Enter 选中直接跳源码、Esc 关闭。OpenIDEA 没有自定义 HTML 浮动视图能力，浮动
    /// 弹窗只能用宿主原生 pick_search；label+description 两行呈现端点信息。
    /// 搜索读整个工程的扫描结果：仍在 60s 任务预算内执行（同面板扫描策略）。
    pub fn pick_endpoint_search(&mut self, ctx: &Invocation) -> Result<(), Error> {
        let _ = self.ensure_scan(ctx)?;
        let Some(scan) = self.scan.as_ref() else {
            let labels = self.labels();
            host::notify(NotificationLevel::Warning, "MyHope Sync", labels.no_project);
            return Ok(());
        };
        let options = SearchOptions::default();
        let build_item = |group: &ControllerGroup, endpoint: &SpringEndpoint| PickItem {
            key: endpoint_key(group, endpoint),
            label: format!("{} {}", endpoint.http_method.as_str(), endpoint.full_path),
            description: Some(format!(
                "{} · {}",
                search::abbreviate_controller_name(&group.controller_qualified_name),
                endpoint.method_name
            )),
        };
        let initial: Vec<PickItem> = scan
            .groups
            .iter()
            .flat_map(|g| g.endpoints.iter().map(move |e| build_item(g, e)))
            .take(PICK_SEARCH_INITIAL)
            .collect();

        let chosen = host::pick_search(
            self.labels().search_title,
            &initial,
            false,
            |query: &str, cursor: Option<&str>| {
                let raw = query.trim();
                let start: usize = cursor.and_then(|c| c.parse().ok()).unwrap_or(0);
                let mut seen = 0usize;
                let mut items = Vec::new();
                let mut next: Option<String> = None;
                'pages: for group in &scan.groups {
                    for endpoint in &group.endpoints {
                        if !raw.is_empty()
                            && !search::match_query(
                                &search::build_search_text(group, endpoint),
                                raw,
                                &options,
                            )
                        {
                            continue;
                        }
                        if seen < start {
                            seen += 1;
                            continue;
                        }
                        if items.len() >= PICK_SEARCH_PAGE {
                            next = Some(seen.to_string());
                            break 'pages;
                        }
                        items.push(build_item(group, endpoint));
                        seen += 1;
                    }
                }
                Ok(PickPage { items, next })
            },
        )?;
        if let Some(keys) = chosen {
            if let Some(key) = keys.into_iter().next() {
                self.open_source(&key)?;
            }
        }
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

/// CSV 字段转义：含逗号/双引号/换行的字段用双引号包裹（双引号加倍）。
fn csv_escape(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') || field.contains('\r') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// 从面板行生成 CSV 文本（UTF-8 BOM 前缀，列头固定，无 BOM 的 Excel 中文会乱码）。
fn build_csv(rows: &[crate::views::panel::PanelRow]) -> String {
    let mut out = String::from("\u{feff}");
    out.push_str("Index,Path,Method,Controller,Parameters,Module,Status,Description\n");
    for row in rows {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            row.index,
            csv_escape(&row.path),
            row.method,
            csv_escape(&row.controller),
            csv_escape(&row.params),
            csv_escape(&row.project),
            status_str(row.status),
            csv_escape(row.description.as_deref().unwrap_or("")),
        ));
    }
    out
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
    project_all: &'a str,
    project_single: &'a str,
    project_multi: &'a str,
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
    use openidea_plugin::HttpResponse;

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

    /// 直接索引的 JSON 应答。
    fn mock_json(status: u16, text: &str) -> openidea_plugin::HttpResponse {
        openidea_plugin::HttpResponse {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: text.as_bytes().to_vec(),
        }
    }

    /// 带网络/storage/secrets + 工程读写/编辑器能力的 mock 工程宿主（views 动作测试需要 project.read）。
    fn mock_project_online() -> MockHost {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "editor.write",
            "clipboard",
            "net:*",
            "secrets",
            "storage",
        ]);
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_secret("api-token", "tok");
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
        // render 不再触发扫描：先模拟页面「就绪」消息让 Ready 分支扫描，再断言数据帧。
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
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
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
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
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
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
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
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
    fn pick_endpoint_search_opens_chosen_source() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        let (key, method_name) = {
            let scan = views.scan.as_ref().unwrap();
            let group = &scan.groups[0];
            (endpoint_key(group, &group.endpoints[0]), group.endpoints[0].method_name.clone())
        };
        // mock pick_search：先 queue 一次查询（初始加载），再让选择器返回该端点 key
        host.queue_pick_query("", None);
        host.answer_next_prompt(Some(&[&key]));
        views.pick_endpoint_search(&invocation).unwrap();
        assert_eq!(host.opened_locations().len(), 1, "应选中后跳转源码");
        let (path, line, _col) = host.opened_locations()[0].clone();
        assert!(path.ends_with("UserController.java"), "path: {path}");
        assert_eq!(line, data::method_line(USER_CONTROLLER, &method_name));
    }

    #[test]
    fn verify_connection_success_notifies_and_persists_binding() {
        let host = mock_project_online();
        // tokenInfo 未绑定 → 走 bindMyHope；返回绑定结果。
        host.on_fetch(|req| {
            let is_bind = req.url.contains("/bind-myhope");
            let body = if is_bind {
                br#"{"ok":true,"access_instance_id":"acc_verified","user_app_id":"app_verified"}"#.to_vec()
            } else {
                // token-info：未绑定（服务端返回空绑定 → 触发 bind）
                br#"{"valid":false}"#.to_vec()
            };
            Ok(HttpResponse { status: 200, headers: vec![], body })
        });
        let views = MyHopeViews::default();
        views.verify_connection().unwrap();
        // 成功 → Info 通知含绑定 id；绑定写回
        assert!(
            host.notifications().iter().any(|n| {
                n.level == NotificationLevel::Info && n.body.contains("acc_verified")
            }),
            "应有 Info 成功通知，notifications: {:?}",
            host.notifications()
        );
        assert_eq!(settings::access_instance_id(), "acc_verified");
        assert_eq!(settings::user_app_id(), "app_verified");
    }

    #[test]
    fn verify_connection_failure_notifies_error_with_reason() {
        let host = mock_project_online();
        host.on_fetch(|_| {
            Ok(HttpResponse {
                status: 401,
                headers: vec![],
                body: br#"{"error":"unauthorized","description":"bad token"}"#.to_vec(),
            })
        });
        let views = MyHopeViews::default();
        views.verify_connection().unwrap();
        // 失败 → Error 通知带真实原因，不静默
        assert!(
            host.notifications().iter().any(|n| n.level == NotificationLevel::Error),
            "notifications: {:?}",
            host.notifications()
        );
    }

    #[test]
    fn search_flow_posts_paginated_results() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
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

    // ---- 服务动作（check / sync / export / target） ----

    #[test]
    fn check_sync_fills_all_unsynced_when_server_empty() {
        let host = mock_project_online();
        settings::set_project_branch_name("web");
        host.on_fetch(|req| {
            let url = req.url.as_str();
            if url.contains("/auth/token-info") {
                return Ok(mock_json(200, r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_1"}"#));
            }
            if url.contains("/workspaces") {
                return Ok(mock_json(200, r#"[{"id":"ws_1","name":"默认","is_default":true}]"#));
            }
            if url.contains("/branches") && !url.contains("oplog") && !url.contains("snapshot") {
                return Ok(mock_json(200, r#"{"items":[{"id":"br_1","name":"web"}]}"#));
            }
            if url.contains("/snapshot") {
                return Ok(mock_json(200, r#"{"data":[]}"#));
            }
            Err(Error::from(format!("unexpected {url}")))
        });
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        views.handle_panel(ClientMessage::CheckSync, &invocation).unwrap();
        // 服务端空快照 → 全部未同步，且面板已刷新
        assert!(!views.statuses.is_empty(), "statuses 应非空");
        assert!(views.statuses.values().all(|s| *s == SyncStatus::UNSYNCED));
        assert!(host.refreshed_views().contains(&PANEL_VIEW.to_string()));
    }

    #[test]
    fn check_sync_notifies_on_missing_branch() {
        let host = mock_project_online();
        settings::set_project_branch_name("no-such");
        host.on_fetch(|req| {
            let url = req.url.as_str();
            if url.contains("/auth/token-info") {
                return Ok(mock_json(200, r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_1"}"#));
            }
            if url.contains("/workspaces") {
                return Ok(mock_json(200, r#"[{"id":"ws_1","name":"默认","is_default":true}]"#));
            }
            if url.contains("/branches") && !url.contains("oplog") && !url.contains("snapshot") {
                return Ok(mock_json(200, r#"{"items":[{"id":"br_1","name":"web"}]}"#));
            }
            Err(Error::from(format!("unexpected {url}")))
        });
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        views.handle_panel(ClientMessage::CheckSync, &invocation).unwrap();
        // 分支不存在 → 状态未填，弹错误通知
        assert!(views.statuses.is_empty());
        assert!(host.notifications().iter().any(|n| n.level == NotificationLevel::Error));
    }

    #[test]
    fn sync_checked_endpoints_pushes_and_marks_synced() {
        let host = mock_project_online();
        settings::set_project_branch_name("web");
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_secret("api-token", "tok");
        host.on_fetch(move |req| {
            let url = req.url.as_str();
            if req.method == "POST" && url.contains("/branches/oplog") {
                // 接受任意分批
                let body: serde_json::Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let n = body["branch_ops"][&key]["ops"].as_array().unwrap().len();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), serde_json::json!({"accepted":true,"server_max_seq":base + n as u64,"commit_version":1}));
                return Ok(mock_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            if url.contains("/auth/token-info") {
                return Ok(mock_json(200, r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_1"}"#));
            }
            if url.contains("/workspaces") {
                return Ok(mock_json(200, r#"[{"id":"ws_1","name":"默认","is_default":true}]"#));
            }
            if url.contains("/branches/oplog/head") {
                return Ok(mock_json(200, r#"{"branch_id":"br_1","workspace_id":"ws_1","current_seq":0,"head_commit_version":1}"#));
            }
            if url.contains("/branches") {
                return Ok(mock_json(200, r#"{"items":[{"id":"br_1","name":"web"}]}"#));
            }
            if url.contains("/snapshot") {
                return Ok(mock_json(200, r#"{"data":[]}"#));
            }
            Err(Error::from(format!("unexpected {url}")))
        });
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        // 取扫描出的第一个端点 key 勾选
        let scan = views.scan.as_ref().unwrap();
        let group = &scan.groups[0];
        let key = endpoint_key(group, &group.endpoints[0]);
        views.handle_panel(
            ClientMessage::State {
                state: UiSnapshot { checked: vec![key.clone()], ..UiSnapshot::default() },
            },
            &invocation,
        ).unwrap();
        // 同步前会先选目标（对齐旧插件）：依次应答工作空间 → 分支两个选择弹窗
        host.answer_next_prompt(Some(&["ws_1"]));
        host.answer_next_prompt(Some(&["br_1"]));
        views.handle_panel(ClientMessage::SyncSelected, &invocation).unwrap();
        // 同步成功 → 该端点被标记为已同步
        assert_eq!(views.statuses.get(&key), Some(&SyncStatus::SYNCED));
        // choose_sync_target 写回了所选工作空间与分支
        assert_eq!(settings::project_workspace_id(), "ws_1");
        assert_eq!(settings::project_branch_id(), "br_1");
    }

    #[test]
    fn sync_without_checked_clears_no_errors() {
        let host = mock_project_online();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        // 未勾选 → toast 提示，不调服务
        views.handle_panel(ClientMessage::SyncSelected, &invocation).unwrap();
        assert!(host.view_messages().iter().any(|(v, m)| v == PANEL_VIEW && m.contains("toast")));
    }

    #[test]
    fn csv_build_escapes_bom_and_lines() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        let scan = views.scan.as_ref().expect("scan populated");
        let rows = crate::views::panel::build_panel_rows(scan, &views.statuses);
        assert!(!rows.is_empty(), "mock 工程应扫描出端点");
        let csv = build_csv(&rows);
        assert!(csv.starts_with('\u{feff}'), "CSV 必须以 UTF-8 BOM 开头");
        assert!(csv.starts_with("\u{feff}Index,Path,Method,Controller,Parameters,Module,Status,Description\n"));
        let lines: Vec<&str> = csv.trim_start_matches('\u{feff}').trim_end().split('\n').collect();
        assert_eq!(lines.len(), rows.len() + 1, "行数 = 表头 + 数据行");
        // 转义：含逗号/引号的字段需包裹并加倍引号
        assert_eq!(csv_escape("a,b"), "\"a,b\"");
        assert_eq!(csv_escape("he said \"hi\""), "\"he said \"\"hi\"\"\"");
        assert_eq!(csv_escape("plain"), "plain");
    }

    #[test]
    fn export_without_scan_toasts_no_data() {
        let host = MockHost::install().with_capabilities(&["secrets", "storage"]);
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_secret("api-token", "tok");
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        // 未扫描 → 提示无数据
        views.handle_panel(ClientMessage::Export, &invocation).unwrap();
        assert!(host.view_messages().iter().any(|(v, m)| v == PANEL_VIEW && m.contains("toast")));
    }
}
