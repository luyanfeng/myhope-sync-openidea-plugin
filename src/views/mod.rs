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

use std::collections::{BTreeMap, BTreeSet, HashSet};

use openidea_plugin::{
    Appearance, Error, FileDialog, FileFilter, Invocation, NotificationLevel, PickItem,
    host,
    views::{Body, View, ViewEvent, Viewport, Views},
};
use serde::Serialize;

use crate::settings;
use crate::myhope::client::{MyHopeClient, log_info};
use crate::spring::parser::{ControllerGroup, SpringEndpoint};
use crate::sync::bridge;
use crate::sync::model::{ItemType, SnapshotItem, SyncStatus};
use crate::sync::service::{self, SyncService};
use crate::views::data::{ScanResult, SourceLocation};
use crate::views::panel::{CopyKind, build_copy_text, build_panel_rows, endpoint_key, status_str, visible_checked_keys, COLUMNS};
use crate::views::protocol::{ClientMessage, SortSnapshot, UiSnapshot};
use crate::views::search::{SearchHit, SearchOptions, SEARCH_PAGE_SIZE, search_scan};

/// 工具窗口面板的 view id（plugin.toml `[[contributes.views]]`）。
pub const PANEL_VIEW: &str = "myhope-panel";
/// 全局搜索弹窗的 dialog id（plugin.toml `[[contributes.dialogs]]`）。
pub const SEARCH_VIEW: &str = "myhope-search-dialog";
/// 同步目标选择弹窗的 dialog id（对齐旧插件 TargetPickerDialog）。
pub const TARGET_VIEW: &str = "myhope-target-dialog";
/// 设置弹窗的 dialog id（复刻旧插件 ProjectAppSettingsConfigurable 的自绘设置页）。
pub const SETTINGS_VIEW: &str = "myhope-settings-dialog";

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
    /// 目标选择弹窗待回推的集合数据（打开时拉取，页面 `target-ready` 时下发）。
    target_picker: Option<TargetPickerData>,
    /// 等待目标确认后真正同步的勾选端点键（同步选中 → 弹目标弹窗 → 确认后执行）。
    pending_sync: Option<BTreeSet<String>>,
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
            target_picker: None,
            pending_sync: None,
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

    /// 渲染设置弹窗的静态页由 host 提供（`web/settings.html`）；
    /// 此处不再渲染 HTML，逻辑与文案走 `settings-ready` → boot 消息回推。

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
                min: c.min_width,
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
                project_all_popup: labels.project_all_popup,
                project_invert: labels.project_invert,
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
            // 工具条「设置」：打开自绘设置弹窗（myhope-settings-dialog，复刻旧插件设置页）。
            ClientMessage::Settings => {
                host::reveal_view(SETTINGS_VIEW)?;
                Ok(())
            }
            // 搜索/设置/目标弹窗的消息不应到达面板，忽略即可。
            ClientMessage::SearchReady
            | ClientMessage::Search { .. }
            | ClientMessage::More
            | ClientMessage::History { .. }
            | ClientMessage::SettingsReady
            | ClientMessage::SettingsReload
            | ClientMessage::SettingsSave { .. }
            | ClientMessage::SettingsVerify { .. }
            | ClientMessage::SettingsCreateWorkspace { .. }
            | ClientMessage::SettingsCreateBranch { .. }
            | ClientMessage::TargetReady
            | ClientMessage::SyncTargetChosen { .. }
            | ClientMessage::SyncTargetCancel => Ok(()),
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

    /// 面板「同步选中」（对齐旧插件 onSyncSelected）：
    /// 1. 确认同步数量（Yes/No 对话框）；2. 工作空间/分支取自设置弹窗配置（不再弹选择）；
    /// 3. 弹目标集合选择浮层（`web/target.html`，含「以项目名生成子目录」复选框）；
    /// 4. 用户在浮层确认（`SyncTargetChosen`）后由 [Self::run_sync_for] 真正推送。
    fn sync_checked_endpoints(&mut self) -> Result<(), Error> {
        let checked: BTreeSet<String> = {
            let scan = self.scan.as_ref().ok_or_else(|| Error::from("尚未扫描，无法同步"))?;
            // 对齐旧插件 getSelectedEndpointsWithGroups：只取「当前项目/过滤后可勾选行」
            // 中被勾选的端点；历史勾选里其它项目/已过滤行的 key 绝不会被误带入。
            let checked = visible_checked_keys(scan, &self.panel.snapshot, &self.statuses);
            if checked.is_empty() {
                self.toast("未勾选任何端点（请先勾选当前视图中要同步的行），无法同步")?;
                return Ok(());
            }
            if bridge::filter_groups_by_keys(&scan.groups, &checked).is_empty() {
                self.toast("勾选的端点已不在扫描结果中，请先刷新")?;
                return Ok(());
            }
            checked
        };

        // 旧插件确认框：同步前确认数量，用户选择「否/取消」则中止。
        let labels = self.labels();
        let body = labels.sync_confirm_body.replace("{0}", &checked.len().to_string());
        if !host::confirm(labels.sync_confirm_title, &body)? {
            return Ok(());
        }

        // 工作空间/分支来自设置弹窗（对齐旧插件 TargetPickerDialog 只读回显），未配置则提示。
        let workspace_id = settings::project_workspace_id();
        let branch_id = settings::project_branch_id();
        if workspace_id.is_empty() || branch_id.is_empty() {
            host::notify(NotificationLevel::Warning, "MyHope Sync", labels.sync_target_not_configured);
            return Ok(());
        }

        // 取目标集合数据（绑定 + 快照树），失败直接暴露（不静默、不带病弹窗）。
        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        let (acc, app) = service::resolve_client_binding(&mut client).map_err(Error::from)?;
        let data = self.build_target_picker(&mut client, &acc, &app, &workspace_id, &branch_id)?;

        self.target_picker = Some(data);
        self.pending_sync = Some(checked);
        host::reveal_view(TARGET_VIEW)?;
        Ok(())
    }

    /// 目标确认后真正执行同步：过滤勾选端点 → 送入 [SyncService] 增量同步 → 成功后标绿。
    ///
    /// 返回用于浮层回显的结果文案；`Ok(None)` 表示无需回显（如绑定被顶掉中断）。
    fn run_sync_for(&mut self, checked: &BTreeSet<String>, target: Option<String>) -> Result<Option<String>, Error> {
        let model_groups = {
            let scan = self.scan.as_ref().ok_or_else(|| Error::from("尚未扫描，无法同步"))?;
            let filtered = bridge::filter_groups_by_keys(&scan.groups, checked);
            if filtered.is_empty() {
                self.toast("勾选的端点已不在扫描结果中，请先刷新")?;
                return Ok(None);
            }
            bridge::controller_groups(&filtered)
        };

        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        let project_name = self.project_name_for_sync();
        let mut svc = SyncService::new(&mut client, &project_name);
        let result = svc.sync_to_myhope(&model_groups, target.as_deref());

        if svc.binding_lost {
            // 绑定被顶掉：sync_to_myhope 内部已调 notify_binding_lost 弹通知（含重绑按钮），
            // 这里只清状态，避免重复通知。
            self.statuses.clear();
            return Ok(None);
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
            for key in checked {
                self.statuses.insert(key.clone(), SyncStatus::SYNCED);
            }
            self.toast(&summary)?;
        } else {
            self.toast(&format!("{summary}：{}", result.errors.join("；")))?;
        }
        host::refresh_view(PANEL_VIEW);
        Ok(Some(summary))
    }

    /// 构建目标选择弹窗数据：解析工作空间/分支名（只读回显）+ 拉当前快照集合树。
    ///
    /// 工作空间/分支列表仅用于回显名字，失败不阻塞（旧插件 TargetPickerDialog 对列表
    /// 错误仍可弹窗）；快照树失败则直接报错中止（避免同步到错误的位置）。
    fn build_target_picker(
        &self,
        client: &mut MyHopeClient,
        acc: &str,
        app: &str,
        workspace_id: &str,
        branch_id: &str,
    ) -> Result<TargetPickerData, Error> {
        let workspace_name = client
            .list_workspaces(acc, app)
            .map(|ws| ws.iter().find(|w| w.id == workspace_id).map(|w| w.name.clone()).unwrap_or_else(|| workspace_id.to_string()))
            .unwrap_or_else(|_| workspace_id.to_string());
        let branch_name = client
            .list_branches(acc, app, 1, 50)
            .map(|bs| bs.iter().find(|b| b.id == branch_id).map(|b| b.name.clone()).unwrap_or_else(|| branch_id.to_string()))
            .unwrap_or_else(|_| branch_id.to_string());

        let items = client
            .get_snapshot(acc, app, workspace_id, branch_id, None)
            .map_err(|e| Error::from(format!("{}: {}", self.labels().sync_snapshot_failed, e.message)))?;
        let collections = build_collection_choices(&items);
        Ok(TargetPickerData {
            workspace_name,
            branch_name,
            saved_target_id: settings::project_target_collection_id(),
            create_sub_dir: settings::create_sub_directory(),
            collections,
        })
    }

    /// 处理目标选择弹窗消息（`myhope-target-dialog`）。
    fn handle_target(&mut self, message: ClientMessage) -> Result<(), Error> {
        match message {
            ClientMessage::TargetReady => self.post_target_boot(),
            ClientMessage::SyncTargetChosen { selected_id, create_sub_directory } => {
                // 写回目标集合与子目录开关（对齐旧插件 TargetPickerDialog.doOKAction）。
                settings::set_create_sub_directory(create_sub_directory, false)?;
                if selected_id.is_empty() {
                    settings::set_project_target_collection_id("");
                } else {
                    settings::set_project_target_collection_id(&selected_id);
                }
                let target = if selected_id.is_empty() { None } else { Some(selected_id) };
                let Some(checked) = self.pending_sync.take() else {
                    self.target_picker = None;
                    return Ok(());
                };
                let result = self.run_sync_for(&checked, target);
                self.target_picker = None;
                match result {
                    Ok(Some(summary)) => self.post_target_synced(true, &summary),
                    Ok(None) => Ok(()),
                    Err(e) => {
                        self.post_target_synced(false, &e.to_string())?;
                        Err(e)
                    }
                }
            }
            ClientMessage::SyncTargetCancel => {
                self.pending_sync = None;
                self.target_picker = None;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// 目标弹窗就绪后回推 boot（集合层级 + 文案 + 当前配置）。无数据通常是浮层被单独
    /// 打开（没有待同步勾选），向页面回一条错误让其提示「先选择工作空间/分支」。
    fn post_target_boot(&self) -> Result<(), Error> {
        let labels = self.labels();
        let Some(data) = &self.target_picker else {
            let json = serde_json::json!({ "op": "error", "text": labels.sync_target_not_configured }).to_string();
            host::post_view_message(TARGET_VIEW, &json)?;
            return Ok(());
        };
        let message = TargetBootMessage {
            op: "boot",
            labels: TargetBootLabels {
                target_title: labels.target_title,
                target_workspace: labels.target_workspace,
                target_branch: labels.target_branch,
                target_root: labels.target_root,
                target_subdir: labels.settings_subdir,
                target_confirm: labels.target_confirm,
                target_cancel: labels.settings_cancel,
                target_path_none: labels.target_path_none,
                target_path_prefix: labels.target_path_prefix,
                target_syncing: labels.target_syncing,
                target_done: labels.target_done,
                target_failed: labels.target_failed,
                target_error: labels.target_error,
            },
            workspace_name: &data.workspace_name,
            branch_name: &data.branch_name,
            saved_target_id: &data.saved_target_id,
            create_sub_dir: data.create_sub_dir,
            collections: &data.collections,
        };
        let json = serde_json::to_string(&message).map_err(|e| Error::from(format!("serialize target boot: {e}")))?;
        host::post_view_message(TARGET_VIEW, &json)?;
        Ok(())
    }

    /// 同步结束后把结果回推到目标弹窗（页面切换为「同步完成/失败」态）。
    fn post_target_synced(&self, ok: bool, text: &str) -> Result<(), Error> {
        let json = serde_json::json!({ "op": "synced", "ok": ok, "text": text }).to_string();
        host::post_view_message(TARGET_VIEW, &json)?;
        Ok(())
    }

    /// 面板「检查同步」（对齐旧插件 onCheckSyncStatus）：只读比对服务端快照。
    /// 只检查**勾选**的端点；不复扫、不刷新整表，仅更新勾选行的状态列（未勾选保持原状）。
    fn check_scan_statuses(&mut self) -> Result<(), Error> {
        let model_groups = {
            let scan = self.scan.as_ref().ok_or_else(|| Error::from("尚未扫描，无法检查"))?;
            // 只检查「当前项目/过滤可见且勾选」的端点（对齐旧插件 onCheckSyncStatus）。
            let checked = visible_checked_keys(scan, &self.panel.snapshot, &self.statuses);
            if checked.is_empty() {
                self.toast("未勾选任何端点，无法检查")?;
                return Ok(());
            }
            let filtered = bridge::filter_groups_by_keys(&scan.groups, &checked);
            if filtered.is_empty() {
                self.toast("勾选的端点已不在扫描结果中，请先刷新")?;
                return Ok(());
            }
            let groups = bridge::controller_groups(&filtered);
            if groups.iter().all(|g| g.endpoints.is_empty()) {
                self.toast("没有可检查的端点")?;
                return Ok(());
            }
            groups
        };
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
                // 只更新勾选行的状态（旧插件：keyToStatus 仅覆盖已勾选行）。
                for (key, st) in statuses {
                    self.statuses.insert(key, st);
                }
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

    /// 对应「文件保存/内容变化」事件：重新扫描工程并刷新面板。
    ///
    /// 搜索弹窗每次打开都会重新扫描，无需这里刷新（dialog 是静态页，刷新只会
    /// 重载 frame 而无意义）。
    pub fn refresh_after_project_change(&mut self, ctx: &Invocation) -> Result<(), Error> {
        if let Some(project) = ctx.project() {
            let root = project.root()?;
            self.scan_project(&project, &root)?;
        }
        host::refresh_view(PANEL_VIEW);
        Ok(())
    }

    fn handle_search(&mut self, message: ClientMessage, ctx: &Invocation) -> Result<(), Error> {
        match message {
            ClientMessage::SearchReady => {
                self.post_search_boot()?;
                // 弹窗打开即扫描（与旧插件一致：输入即搜；但先确保扫描缓存可用）
                let _ = self.ensure_scan(ctx)?;
                Ok(())
            }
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
            // 面板/设置/目标弹窗类消息不应到达搜索视图，忽略即可。
            ClientMessage::Ready
            | ClientMessage::State { .. }
            | ClientMessage::Copy { .. }
            | ClientMessage::CopyEndpoint { .. }
            | ClientMessage::Refresh { .. }
            | ClientMessage::SyncSelected
            | ClientMessage::CheckSync
            | ClientMessage::Export
            | ClientMessage::Settings
            | ClientMessage::SettingsReady
            | ClientMessage::SettingsReload
            | ClientMessage::SettingsSave { .. }
            | ClientMessage::SettingsVerify { .. }
            | ClientMessage::SettingsCreateWorkspace { .. }
            | ClientMessage::SettingsCreateBranch { .. }
            | ClientMessage::TargetReady
            | ClientMessage::SyncTargetChosen { .. }
            | ClientMessage::SyncTargetCancel => Ok(()),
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

    /// 搜索弹窗 boot：向静态页下发当前语言文案（页面骨架预置占位符，收到后填充）。
    fn post_search_boot(&self) -> Result<(), Error> {
        let labels = self.labels();
        let message = SearchBootMessage {
            op: "boot",
            labels: SearchBootLabels {
                search_title: labels.search_title,
                search_placeholder: labels.search_placeholder,
                search_type_to_search: labels.search_type_to_search,
                search_no_match: labels.search_no_match,
                search_load_more: labels.search_load_more,
                search_history_hint: labels.search_history_hint,
                search_navigate_hint: labels.search_navigate_hint,
                search_limit_module: labels.search_limit_module,
                search_case_sensitive: labels.search_case_sensitive,
                search_word_match: labels.search_word_match,
                search_ignore_order: labels.search_ignore_order,
            },
        };
        let json = serde_json::to_string(&message).map_err(|e| Error::from(format!("serialize search boot: {e}")))?;
        host::post_view_message(SEARCH_VIEW, &json)?;
        Ok(())
    }

    // ====================================================================
    //  设置弹窗（myhope-settings-dialog）
    // ====================================================================

    /// 处理设置弹窗消息。页面只发意图，配置读写与网络请求都在这里执行。
    fn handle_settings(&mut self, message: ClientMessage, _ctx: &Invocation) -> Result<(), Error> {
        match message {
            ClientMessage::SettingsReady | ClientMessage::SettingsReload => {
                // 静态页就绪：先下发文案（settings-boot），再回推表单状态与目标选项。
                self.post_settings_boot()?;
                self.post_settings_state()?;
                // 已绑定才自动加载目标列表（对齐旧插件：验证连接后再加载）
                if !settings::access_instance_id().is_empty() && !settings::user_app_id().is_empty() {
                    if let Err(e) = self.post_settings_targets() {
                        self.post_settings_error(&e.to_string())?;
                    }
                }
                Ok(())
            }
            ClientMessage::SettingsSave {
                server_url,
                api_token,
                language,
                log_level,
                workspace_id,
                branch_id,
                branch_name,
                auto_publish_pr,
                pr_target_branch_id,
                create_sub_directory,
                sync_to_global,
            } => {
                let result = (|| -> Result<(), String> {
                    settings::set_server_url(&server_url, sync_to_global)?;
                    if !api_token.trim().is_empty() {
                        settings::set_api_token(api_token.trim())?;
                    }
                    settings::set_language(&language, sync_to_global)?;
                    settings::set_log_level(&log_level, sync_to_global)?;
                    settings::set_auto_publish_pr(auto_publish_pr, sync_to_global)?;
                    settings::set_pr_target_branch_id(&pr_target_branch_id, sync_to_global)?;
                    settings::set_create_sub_directory(create_sub_directory, sync_to_global)?;
                    // 同步目标始终写项目级（工作空间/分支按工程隔离）
                    settings::set_project_workspace_id(&workspace_id);
                    settings::set_project_branch_id(&branch_id);
                    if !branch_name.is_empty() {
                        settings::set_project_branch_name(&branch_name);
                    }
                    Ok(())
                })();
                match result {
                    Ok(()) => self.post_settings_saved(self.labels().settings_saved),
                    Err(e) => self.post_settings_error(&e),
                }
            }
            ClientMessage::SettingsVerify { server_url, api_token, sync_to_global } => {
                self.verify_settings(&server_url, &api_token, sync_to_global)
            }
            ClientMessage::SettingsCreateWorkspace { name } => self.create_workspace_from_settings(&name),
            ClientMessage::SettingsCreateBranch { name } => self.create_branch_from_settings(&name),
            _ => Ok(()),
        }
    }

    /// 弹窗 boot：下发设置页文案与 token 占位等变量（静态页 data-i18n 填充）。
    fn post_settings_boot(&self) -> Result<(), Error> {
        let labels = self.labels();
        let message = SettingsBootMessage {
            op: "settings-boot",
            labels: SettingsI18nLabels {
                settings_group_server: labels.settings_group_server,
                settings_server_url: labels.settings_server_url,
                settings_api_token: labels.settings_api_token,
                settings_instance_id: labels.settings_instance_id,
                settings_show_tokens: labels.settings_show_tokens,
                settings_show_tokens_comment: labels.settings_show_tokens_comment,
                settings_sync_to_global: labels.settings_sync_to_global,
                settings_verify: labels.settings_verify,
                settings_sync_to_global_comment: labels.settings_sync_to_global_comment,
                settings_group_target: labels.settings_group_target,
                settings_workspace: labels.settings_workspace,
                settings_branch: labels.settings_branch,
                settings_create_workspace: labels.settings_create_workspace,
                settings_create_branch: labels.settings_create_branch,
                settings_target_comment: labels.settings_target_comment,
                settings_group_pr: labels.settings_group_pr,
                settings_auto_publish_pr: labels.settings_auto_publish_pr,
                settings_auto_publish_pr_comment: labels.settings_auto_publish_pr_comment,
                settings_pr_target_branch: labels.settings_pr_target_branch,
                settings_pr_comment: labels.settings_pr_comment,
                settings_group_language: labels.settings_group_language,
                settings_language: labels.settings_language,
                settings_language_comment: labels.settings_language_comment,
                settings_use_global_default: labels.settings_use_global_default,
                settings_group_logging: labels.settings_group_logging,
                settings_log_level: labels.settings_log_level,
                settings_logging_comment: labels.settings_logging_comment,
                settings_subdir: labels.settings_subdir,
                settings_subdir_comment: labels.settings_subdir_comment,
                settings_group_note: labels.settings_group_note,
                settings_note: labels.settings_note,
                settings_apply: labels.settings_apply,
                settings_cancel: labels.settings_cancel,
            },
            boot: SettingsBootLabels {
                token_stored: labels.settings_token_stored,
                token_empty: labels.settings_token_empty,
                verify_enter_url: labels.settings_verify_enter_url,
                verify_enter_token: labels.settings_verify_enter_token,
                verifying: labels.settings_verify_verifying,
                verify_success: labels.settings_verify_success,
                verify_bound: labels.settings_verify_bound,
                verify_not_bound: labels.settings_verify_not_bound,
                workspace_name: labels.settings_workspace_name,
                branch_name: labels.settings_branch_name,
            },
        };
        let json = serde_json::to_string(&message).map_err(|e| Error::from(format!("serialize settings boot: {e}")))?;
        host::post_view_message(SETTINGS_VIEW, &json)?;
        Ok(())
    }

    /// 回推当前配置给设置弹窗。
    fn post_settings_state(&self) -> Result<(), Error> {
        let state = SettingsStateMessage {
            op: "settings-state",
            state: SettingsStatePayload {
                server_url: settings::server_url(),
                has_token: settings::has_api_token(),
                instance_id: settings::get_or_create_instance_id(),
                language: settings::layered_language_or_global(),
                log_level: settings::layered_log_level_or_global(),
                workspace_id: settings::project_workspace_id(),
                branch_id: settings::project_branch_id(),
                auto_publish_pr: settings::auto_publish_pr(),
                pr_target_branch_id: settings::pr_target_branch_id(),
                create_sub_directory: settings::create_sub_directory(),
            },
        };
        self.post_settings_json(&state)
    }

    /// 拉取并把工作空间/分支列表回推给设置弹窗（需已绑定）。
    fn post_settings_targets(&self) -> Result<(), Error> {
        let mut client = service::build_client().map_err(|e| Error::from(e))?;
        let (acc, app) = service::resolve_client_binding(&mut client).map_err(Error::from)?;
        let workspaces = client
            .list_workspaces(&acc, &app)
            .map_err(|e| Error::from(format!("获取工作空间失败: {}", e.message)))?;
        let branches = client
            .list_branches(&acc, &app, 1, 100)
            .map_err(|e| Error::from(format!("获取分支失败: {}", e.message)))?;
        let ws_items: Vec<SettingsOption> =
            workspaces.iter().map(|w| SettingsOption { id: w.id.clone(), name: w.name.clone() }).collect();
        let br_items: Vec<SettingsOption> =
            branches.iter().map(|b| SettingsOption { id: b.id.clone(), name: b.name.clone() }).collect();
        let message = SettingsTargetsMessage {
            op: "settings-targets",
            workspaces: &ws_items,
            branches: &br_items,
            workspace_id: settings::project_workspace_id(),
            branch_id: settings::project_branch_id(),
            pr_target_branch_id: settings::pr_target_branch_id(),
        };
        self.post_settings_json(&message)
    }

    /// 校验 Token 并建立绑定（对齐旧插件 verifyTokens：tokenInfo → 未绑定则 bind → 写回）。
    /// 结果以 `settings-verify-result` 回推，含成功/失败的明确文案。
    fn verify_settings(&mut self, server_url: &str, api_token: &str, sync_to_global: bool) -> Result<(), Error> {
        let labels = self.labels();
        if server_url.trim().is_empty() {
            return self.post_verify_result(false, labels.settings_verify_enter_url);
        }
        if api_token.trim().is_empty() && !settings::has_api_token() {
            return self.post_verify_result(false, labels.settings_verify_enter_token);
        }
        // 表单里的新值先落地（未改动则沿用已存值/占位符）
        if let Err(e) = settings::set_server_url(server_url, sync_to_global) {
            return self.post_verify_result(false, &e);
        }
        if !api_token.trim().is_empty() {
            if let Err(e) = settings::set_api_token(api_token.trim()) {
                return self.post_verify_result(false, &e);
            }
        }
        let mut client = match service::build_client() {
            Ok(c) => c,
            Err(e) => return self.post_verify_result(false, &e),
        };
        match service::resolve_client_binding(&mut client) {
            Ok((acc, app)) => {
                let text = format!("{}  access_instance_id={acc}, user_app_id={app}", labels.settings_verify_success);
                self.post_verify_result(true, &text)?;
                // 绑定成功 → 自动加载同步目标下拉（对齐旧插件 reloadTargetsAsync）
                if let Err(e) = self.post_settings_targets() {
                    self.post_settings_error(&e.to_string())?;
                }
                Ok(())
            }
            Err(e) => self.post_verify_result(false, &e),
        }
    }

    /// 新建工作空间（对齐旧插件 onCreateWorkspace：需已绑定，id 由名称派生）。
    fn create_workspace_from_settings(&mut self, name: &str) -> Result<(), Error> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        let result = (|| -> Result<(), String> {
            let mut client = service::build_client()?;
            let (acc, app) = service::resolve_client_binding(&mut client)?;
            let user_id = settings::get_or_create_myhope_user_id();
            let id = crate::sync::model::generate_entity_id("ws", name);
            client
                .create_workspace(&acc, &app, &id, name, &user_id)
                .map_err(|e| format!("创建失败: {}", e.message))?;
            settings::set_project_workspace_id(&id);
            Ok(())
        })();
        match result {
            Ok(()) => {
                // 创建成功后刷新下拉
                if let Err(e) = self.post_settings_targets() {
                    self.post_settings_error(&e.to_string())?;
                }
                Ok(())
            }
            Err(e) => self.post_settings_error(&e),
        }
    }

    /// 新建分支（对齐旧插件 onCreateBranch：需已选工作空间，id 由名称派生）。
    fn create_branch_from_settings(&mut self, name: &str) -> Result<(), Error> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        let workspace_id = settings::project_workspace_id();
        if workspace_id.is_empty() {
            return self.post_settings_error("请先选择工作空间");
        }
        let result = (|| -> Result<(), String> {
            let mut client = service::build_client()?;
            let (acc, app) = service::resolve_client_binding(&mut client)?;
            let id = crate::sync::model::generate_entity_id("br", name);
            client
                .create_branch(&acc, &app, &workspace_id, &id, name, "private", None)
                .map_err(|e| format!("创建失败: {}", e.message))?;
            settings::set_project_branch_id(&id);
            settings::set_project_branch_name(name);
            Ok(())
        })();
        match result {
            Ok(()) => {
                if let Err(e) = self.post_settings_targets() {
                    self.post_settings_error(&e.to_string())?;
                }
                Ok(())
            }
            Err(e) => self.post_settings_error(&e),
        }
    }

    fn post_verify_result(&self, ok: bool, text: &str) -> Result<(), Error> {
        let message = SettingsVerifyResult { op: "settings-verify-result", ok, text };
        self.post_settings_json(&message)
    }

    fn post_settings_saved(&self, text: &str) -> Result<(), Error> {
        let message = SettingsSavedMessage { op: "settings-saved", text };
        self.post_settings_json(&message)
    }

    fn post_settings_error(&self, text: &str) -> Result<(), Error> {
        let message = SettingsErrorMessage { op: "settings-error", text };
        self.post_settings_json(&message)
    }

    fn post_settings_json<T: Serialize>(&self, message: &T) -> Result<(), Error> {
        let json = serde_json::to_string(message).map_err(|e| Error::from(format!("serialize settings message: {e}")))?;
        host::post_view_message(SETTINGS_VIEW, &json)?;
        Ok(())
    }

    /// 打开全局搜索弹窗（`myhope-search-dialog`，Search Everywhere 式浮层）。
    ///
    /// dialog 页面是包内静态 `web/search.html`：打开即保活。页面就绪后发
    /// `search-ready`，Rust 回推当前语言文案并做后台扫描；随后的过滤/分页/
    /// 历史回溯都走 `handle_search`。相比被替换的原生 `pick_search`，
    /// 视觉与交互（回车跳源码、上下选择、Alt+A 历史、点外部关闭）对齐旧插件。
    pub fn reveal_search(&self) -> Result<(), Error> {
        // 扫描在页面就绪（SearchReady）时执行，这里只负责弹起浮层。
        host::reveal_view(SEARCH_VIEW)?;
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
            // 搜索/设置/目标弹窗都是静态页（web/*.html），宿主不调用 Dialog 的 render。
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
            SETTINGS_VIEW => self.handle_settings(message, ctx),
            TARGET_VIEW => self.handle_target(message),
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
    /// 拖拽调宽的宽度下限（对应 `panel::COLUMNS` 的 min_width）。
    min: u32,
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
    project_all_popup: &'a str,
    project_invert: &'a str,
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

/// 搜索弹窗 boot 的文案（页面骨架占位符等待填充）。
#[derive(Serialize)]
struct SearchBootMessage<'a> {
    op: &'static str,
    labels: SearchBootLabels<'a>,
}

/// 搜索弹窗占位文案字段（与 `web/search.html` 的 boot.labels 一一对应）。
#[derive(Serialize)]
struct SearchBootLabels<'a> {
    search_title: &'a str,
    search_placeholder: &'a str,
    search_type_to_search: &'a str,
    search_no_match: &'a str,
    search_load_more: &'a str,
    search_history_hint: &'a str,
    search_navigate_hint: &'a str,
    search_limit_module: &'a str,
    search_case_sensitive: &'a str,
    search_word_match: &'a str,
    search_ignore_order: &'a str,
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

// ---- 目标选择弹窗消息（对齐旧插件 TargetPickerDialog，camelCase 与 JS 对齐）----

/// 目标选择弹窗 boot：下发文案 + 工作空间/分支回显 + 集合层级 + 当前配置。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetBootMessage<'a> {
    op: &'static str,
    labels: TargetBootLabels<'a>,
    workspace_name: &'a str,
    branch_name: &'a str,
    saved_target_id: &'a str,
    create_sub_dir: bool,
    collections: &'a [TargetCollectionChoice],
}

/// 目标弹窗文案（与 `web/target.html` 的 boot.labels 一一对应）。
/// 页面按 snake_case 读取 labels（与搜索弹窗一致），不做 camelCase 转换。
#[derive(Serialize)]
struct TargetBootLabels<'a> {
    target_title: &'a str,
    target_workspace: &'a str,
    target_branch: &'a str,
    target_root: &'a str,
    target_subdir: &'a str,
    target_confirm: &'a str,
    target_cancel: &'a str,
    target_path_none: &'a str,
    target_path_prefix: &'a str,
    target_syncing: &'a str,
    target_done: &'a str,
    target_failed: &'a str,
    target_error: &'a str,
}

/// 目标选择弹窗一次打开所需的全部数据（打开时拉取，`target-ready` 时下发页面）。
#[derive(Debug)]
struct TargetPickerData {
    workspace_name: String,
    branch_name: String,
    saved_target_id: String,
    create_sub_dir: bool,
    collections: Vec<TargetCollectionChoice>,
}

/// 集合层级的一行：`indent` 用于前端缩进，`path` 为从根到该集合的「/」路径。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TargetCollectionChoice {
    id: String,
    indent: u32,
    title: String,
    path: String,
}

/// 从服务端快照构建集合层级选项（对齐旧插件 TargetPickerDialog 快照树）：
/// 仅保留 `COLLECTION` 条目，按 `parent_id` 组织层级，孤儿节点（父集合缺失）当根处理。
fn build_collection_choices(items: &[SnapshotItem]) -> Vec<TargetCollectionChoice> {
    let cols: Vec<&SnapshotItem> = items.iter().filter(|i| i.r#type == ItemType::COLLECTION).collect();
    let ids: HashSet<&str> = cols.iter().map(|c| c.id.as_str()).collect();
    let mut children: BTreeMap<&str, Vec<&SnapshotItem>> = BTreeMap::new();
    let mut roots: Vec<&SnapshotItem> = Vec::new();
    for c in &cols {
        match c.parent_id.as_deref() {
            Some(parent) if ids.contains(parent) => children.entry(parent).or_default().push(c),
            _ => roots.push(c),
        }
    }
    let mut out = Vec::new();
    fn walk(
        c: &SnapshotItem,
        indent: u32,
        prefix: &mut Vec<String>,
        children: &BTreeMap<&str, Vec<&SnapshotItem>>,
        out: &mut Vec<TargetCollectionChoice>,
    ) {
        prefix.push(c.title.clone());
        out.push(TargetCollectionChoice {
            id: c.id.clone(),
            indent,
            title: c.title.clone(),
            path: prefix.join("/"),
        });
        if let Some(kids) = children.get(c.id.as_str()) {
            for k in kids {
                walk(k, indent + 1, prefix, children, out);
            }
        }
        prefix.pop();
    }
    for r in roots {
        walk(r, 0, &mut Vec::new(), &children, &mut out);
    }
    out
}

// ---- 设置弹窗消息（camelCase 与 JS 对齐）----

/// 设置弹窗 boot 消息：下发 `i18n`（data-i18n 填充）与 `boot` 变量（token 占位等）。
#[derive(Serialize)]
struct SettingsBootMessage<'a> {
    op: &'static str,
    labels: SettingsI18nLabels<'a>,
    boot: SettingsBootLabels<'a>,
}

/// 设置弹窗占位文案字段（与 `web/settings.html` 的 data-i18n 键一一对应，snake_case）。
#[derive(Serialize)]
struct SettingsI18nLabels<'a> {
    settings_group_server: &'a str,
    settings_server_url: &'a str,
    settings_api_token: &'a str,
    settings_instance_id: &'a str,
    settings_show_tokens: &'a str,
    settings_show_tokens_comment: &'a str,
    settings_sync_to_global: &'a str,
    settings_verify: &'a str,
    settings_sync_to_global_comment: &'a str,
    settings_group_target: &'a str,
    settings_workspace: &'a str,
    settings_branch: &'a str,
    settings_create_workspace: &'a str,
    settings_create_branch: &'a str,
    settings_target_comment: &'a str,
    settings_group_pr: &'a str,
    settings_auto_publish_pr: &'a str,
    settings_auto_publish_pr_comment: &'a str,
    settings_pr_target_branch: &'a str,
    settings_pr_comment: &'a str,
    settings_group_language: &'a str,
    settings_language: &'a str,
    settings_language_comment: &'a str,
    settings_use_global_default: &'a str,
    settings_group_logging: &'a str,
    settings_log_level: &'a str,
    settings_logging_comment: &'a str,
    settings_subdir: &'a str,
    settings_subdir_comment: &'a str,
    settings_group_note: &'a str,
    settings_note: &'a str,
    settings_apply: &'a str,
    settings_cancel: &'a str,
}

/// 设置弹窗 boot 的变量（token 占位、校验提示、新建对话框标题）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsBootLabels<'a> {
    token_stored: &'a str,
    token_empty: &'a str,
    verify_enter_url: &'a str,
    verify_enter_token: &'a str,
    verifying: &'a str,
    verify_success: &'a str,
    verify_bound: &'a str,
    verify_not_bound: &'a str,
    workspace_name: &'a str,
    branch_name: &'a str,
}

/// 设置弹窗初始状态负载。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsStatePayload {
    server_url: String,
    has_token: bool,
    instance_id: String,
    language: String,
    log_level: String,
    workspace_id: String,
    branch_id: String,
    auto_publish_pr: bool,
    pr_target_branch_id: String,
    create_sub_directory: bool,
}

/// `settings-state` 消息。
#[derive(Serialize)]
struct SettingsStateMessage {
    op: &'static str,
    state: SettingsStatePayload,
}

/// 工作空间/分支下拉项。
#[derive(Serialize)]
struct SettingsOption {
    id: String,
    name: String,
}

/// `settings-targets` 消息。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsTargetsMessage<'a> {
    op: &'static str,
    workspaces: &'a [SettingsOption],
    branches: &'a [SettingsOption],
    workspace_id: String,
    branch_id: String,
    pr_target_branch_id: String,
}

/// `settings-verify-result` 消息。
#[derive(Serialize)]
struct SettingsVerifyResult<'a> {
    op: &'static str,
    ok: bool,
    text: &'a str,
}

/// `settings-saved` 消息。
#[derive(Serialize)]
struct SettingsSavedMessage<'a> {
    op: &'static str,
    text: &'a str,
}

/// `settings-error` 消息。
#[derive(Serialize)]
struct SettingsErrorMessage<'a> {
    op: &'static str,
    text: &'a str,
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
        assert!(html.contains("row-actions"));
        assert!(html.contains("row-filter"));
        assert!(html.contains("row-batch"));
        assert!(html.contains("tablewrap"));
        assert!(html.contains("__MYHOPE__"));
        assert!(html.contains("/api/users/list"));
        assert!(html.contains("web"));
        // boot JSON 转义：源码里不含 `</script>` 泄漏
        assert!(!html.contains("</script><script"));
    }

    #[test]
    fn search_ready_posts_boot_labels() {
        let host = mock_project();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        // 弹窗页面就绪：应回推 boot 文案（含搜索框占位符/keyboard 提示）。
        views.handle_search(ClientMessage::SearchReady, &invocation).unwrap();
        let messages = host.view_messages();
        let boot = messages
            .iter()
            .find(|(view, m)| view == SEARCH_VIEW && m.contains("\"op\":\"boot\""))
            .map(|(_, m)| m.clone())
            .expect("boot posted");
        let value: serde_json::Value = serde_json::from_str(&boot).unwrap();
        assert!(value["labels"].get("search_title").is_some());
        assert!(value["labels"].get("search_placeholder").is_some());
        // 就绪即触发后台扫描（打开即可浏览）
        assert!(views.scan.is_some());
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
    fn reveal_search_opens_dialog() {
        let host = mock_project();
        let views = MyHopeViews::default();
        let _invocation = host.invocation();
        views.reveal_search().unwrap();
        assert!(host.revealed_views().contains(&SEARCH_VIEW.to_string()));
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
    fn settings_ready_posts_state_with_current_values() {
        let host = mock_project_online();
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_settings(ClientMessage::SettingsReady, &invocation).unwrap();
        let messages = host.view_messages();
        let state_msg = messages
            .iter()
            .find(|(view, m)| view == SETTINGS_VIEW && m.contains("\"op\":\"settings-state\""))
            .map(|(_, m)| m.clone())
            .expect("settings-state posted");
        let value: serde_json::Value = serde_json::from_str(&state_msg).unwrap();
        assert_eq!(value["state"]["serverUrl"], "https://myhope.example");
        assert_eq!(value["state"]["hasToken"], true);
        assert!(value["state"]["language"].is_string());
        assert!(value["state"]["logLevel"].is_string());
    }

    #[test]
    fn settings_save_persists_fields_and_acknowledges() {
        let host = mock_project_online();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views
            .handle_settings(
                ClientMessage::SettingsSave {
                    server_url: "https://saved.example".into(),
                    api_token: "tok_new".into(),
                    language: "zh-CN".into(),
                    log_level: "DEBUG".into(),
                    workspace_id: "ws_1".into(),
                    branch_id: "br_1".into(),
                    branch_name: "feature/x".into(),
                    auto_publish_pr: true,
                    pr_target_branch_id: "br_main".into(),
                    create_sub_directory: false,
                    sync_to_global: false,
                },
                &invocation,
            )
            .unwrap();
        let messages = host.view_messages();
        let saved = messages
            .iter()
            .find(|(view, m)| view == SETTINGS_VIEW && m.contains("\"op\":\"settings-saved\""))
            .map(|(_, m)| m.clone())
            .expect("settings-saved posted");
        assert_eq!(saved, r#"{"op":"settings-saved","text":"设置已保存"}"#);
        assert_eq!(settings::server_url(), "https://saved.example");
        assert_eq!(settings::layered_language_or_global(), "zh-CN");
        assert_eq!(settings::layered_log_level_or_global(), "DEBUG");
        assert_eq!(settings::project_workspace_id(), "ws_1");
        assert_eq!(settings::project_branch_id(), "br_1");
        assert_eq!(settings::auto_publish_pr(), true);
    }

    #[test]
    fn settings_save_without_token_keeps_existing() {
        let host = mock_project_online();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        // api_token 为空串：不应覆盖已存令牌
        views
            .handle_settings(
                ClientMessage::SettingsSave {
                    server_url: "https://keep.example".into(),
                    api_token: String::new(),
                    language: "en".into(),
                    log_level: "INFO".into(),
                    workspace_id: String::new(),
                    branch_id: String::new(),
                    branch_name: String::new(),
                    auto_publish_pr: false,
                    pr_target_branch_id: String::new(),
                    create_sub_directory: true,
                    sync_to_global: false,
                },
                &invocation,
            )
            .unwrap();
        assert!(settings::has_api_token(), "空 Token 不应清除已存令牌");
    }

    #[test]
    fn settings_verify_success_returns_binding_and_saves() {
        let host = mock_project_online();
        host.on_fetch(|req| {
            let is_bind = req.url.contains("/bind-myhope");
            let body = if is_bind {
                br#"{"ok":true,"access_instance_id":"acc_s","user_app_id":"app_s"}"#.to_vec()
            } else {
                br#"{"valid":false}"#.to_vec()
            };
            Ok(HttpResponse { status: 200, headers: vec![], body })
        });
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views
            .handle_settings(
                ClientMessage::SettingsVerify {
                    server_url: "https://verify.example".into(),
                    api_token: "tok_v".into(),
                    sync_to_global: false,
                },
                &invocation,
            )
            .unwrap();
        let messages = host.view_messages();
        let result = messages
            .iter()
            .find(|(view, m)| view == SETTINGS_VIEW && m.contains("\"op\":\"settings-verify-result\""))
            .map(|(_, m)| m.clone())
            .expect("verify-result posted");
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(value["ok"], true);
        assert!(value["text"].as_str().unwrap().contains("acc_s"));
        assert_eq!(settings::access_instance_id(), "acc_s");
        assert_eq!(settings::user_app_id(), "app_s");
    }

    #[test]
    fn settings_verify_empty_url_reports_validation_error() {
        let host = mock_project_online();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views
            .handle_settings(
                ClientMessage::SettingsVerify {
                    server_url: "  ".into(),
                    api_token: "tok_x".into(),
                    sync_to_global: false,
                },
                &invocation,
            )
            .unwrap();
        let messages = host.view_messages();
        let result = messages
            .iter()
            .find(|(view, m)| view == SETTINGS_VIEW && m.contains("\"op\":\"settings-verify-result\""))
            .map(|(_, m)| m.clone())
            .expect("verify-result posted");
        let value: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(value["ok"], false);
        assert!(value["text"].as_str().unwrap().contains("URL"));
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
        assert_eq!(value["hits"][0]["httpMethod"], "GET");
        // SearchHit 序列化为 camelCase，与页面 JS（h.lineHtml/h.subHtml）对齐
        assert!(value["hits"][0]["lineHtml"].is_string(), "json: {json}");
        assert!(value["hits"][0]["subHtml"].is_string(), "json: {json}");
        assert!(!value["hits"][0].get("line_html").is_some());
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
        // 勾选一个端点再检查（旧插件 onCheckSyncStatus 只查勾选行）
        let scan = views.scan.as_ref().unwrap();
        let group = &scan.groups[0];
        let key = endpoint_key(group, &group.endpoints[0]);
        views.handle_panel(
            ClientMessage::State {
                state: UiSnapshot { checked: vec![key.clone()], ..UiSnapshot::default() },
            },
            &invocation,
        ).unwrap();
        views.handle_panel(ClientMessage::CheckSync, &invocation).unwrap();
        // 服务端空快照 → 勾选行全部未同步，且面板已刷新
        assert!(!views.statuses.is_empty(), "statuses 应非空");
        assert!(views.statuses.values().all(|s| *s == SyncStatus::UNSYNCED));
        assert!(host.refreshed_views().contains(&PANEL_VIEW.to_string()));
    }

    #[test]
    fn check_sync_without_checked_rows_toasts_and_skips() {
        let host = mock_project_online();
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        // 未勾选任何行 → 提示且不发网络请求（对齐旧插件 noSelection 提示）
        views.handle_panel(ClientMessage::CheckSync, &invocation).unwrap();
        assert!(views.statuses.is_empty(), "未勾选不应填入任何状态");
        assert!(host.view_messages().iter().any(|(v, m)| v == PANEL_VIEW && m.contains("toast")));
        assert_eq!(host.fetches(), 0, "未勾选不应发起请求");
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
        // 勾选一个端点：分支缺失的错误得在走到网络比对后才出现
        let scan = views.scan.as_ref().unwrap();
        let group = &scan.groups[0];
        let key = endpoint_key(group, &group.endpoints[0]);
        views.handle_panel(
            ClientMessage::State {
                state: UiSnapshot { checked: vec![key.clone()], ..UiSnapshot::default() },
            },
            &invocation,
        ).unwrap();
        views.handle_panel(ClientMessage::CheckSync, &invocation).unwrap();
        // 分支不存在 → 状态未填，弹错误通知
        assert!(views.statuses.is_empty());
        assert!(host.notifications().iter().any(|n| n.level == NotificationLevel::Error));
    }

    #[test]
    fn sync_checked_endpoints_confirms_opens_target_picker_and_pushes() {
        let host = mock_project_online();
        settings::set_project_branch_name("web");
        settings::set_project_workspace_id("ws_1");
        settings::set_project_branch_id("br_1");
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
        // 确认同步数量（旧插件 Yes/No 确认框）
        host.answer_next_prompt(Some(&["ok"]));
        views.handle_panel(ClientMessage::SyncSelected, &invocation).unwrap();
        // 不再弹工作空间/分支 QuickPick：改为打开目标选择浮层并回推 boot（含集合层级）
        assert!(host.revealed_views().contains(&TARGET_VIEW.to_string()));
        // 页面就绪 → Rust 回推 boot
        views
            .handle(TARGET_VIEW, ViewEvent::Message(r#"{"op":"target-ready"}"#.into()), &invocation)
            .unwrap();
        let boot = host
            .view_messages()
            .iter()
            .find(|(v, m)| v == TARGET_VIEW && m.contains("\"op\":\"boot\""))
            .map(|(_, m)| m.clone())
            .expect("target boot posted");
        let value: serde_json::Value = serde_json::from_str(&boot).unwrap();
        assert!(value["collections"].is_array());
        // 用户在浮层确认目标（根级）并勾选「以项目名生成子目录」→ 真正同步并标绿
        views
            .handle(
                TARGET_VIEW,
                ViewEvent::Message(r#"{"op":"sync-target-chosen","selectedId":"","createSubDirectory":true}"#.into()),
                &invocation,
            )
            .unwrap();
        assert_eq!(views.statuses.get(&key), Some(&SyncStatus::SYNCED));
        assert!(views.pending_sync.is_none(), "确认后清空待同步集");
        assert_eq!(settings::project_target_collection_id(), "", "根级 → 清空目标集合");
        assert!(settings::create_sub_directory(), "复选框写回子目录开关");
    }

    #[test]
    fn sync_only_pushes_checked_endpoints_of_selected_project() {
        // 用户「选的是 nethall 项目」（面板项目下拉只勾了 nethall），
        // 但历史勾选 checked 里残留了另一个项目（web）端点的 key。
        // 同步选中必须只推当前所选项目（nethall）的端点 —— 对齐旧插件
        // getSelectedEndpointsWithGroups（只遍历可见行取勾选，绝不带出其它项目）。
        let host = mock_project_online();
        host.add_file(
            "nethall/src/main/java/com/example/nethall/NethallController.java",
            r#"
package com.example.nethall;
import org.springframework.web.bind.annotation.*;
@RestController
@RequestMapping("/api/nethall")
public class NethallController {
    @GetMapping("/ping")
    public String ping() { return null; }
}
"#,
        );
        host.add_file("nethall/pom.xml", "<project/>");
        settings::set_project_branch_name("web");
        settings::set_project_workspace_id("ws_1");
        settings::set_project_branch_id("br_1");
        let pushed: std::sync::Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>> = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        host.on_fetch({
            let pushed = std::sync::Arc::clone(&pushed);
            move |req| {
                let url = req.url.as_str();
                if req.method == "POST" && url.contains("/branches/oplog") {
                    pushed.lock().unwrap().push((url.to_string(), req.body.clone().unwrap_or_default()));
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
            }
        });
        let mut views = MyHopeViews::default();
        let invocation = host.invocation();
        views.handle_panel(ClientMessage::Ready, &invocation).unwrap();
        views.render(PANEL_VIEW, Some(Viewport { first_row: 0, rows: 10 }), &invocation).unwrap();
        // 两个项目的端点 key：web 的已勾选（残留）+ nethall 的已勾选
        let scan = views.scan.as_ref().unwrap();
        let mut checked_keys = Vec::new();
        for group in &scan.groups {
            for ep in &group.endpoints {
                checked_keys.push(endpoint_key(group, ep));
            }
        }
        assert_eq!(checked_keys.len(), 3, "web 2 个 + nethall 1 个");
        // 面板项目下拉只勾了 nethall；snapshot.projects 记录当前所选项目
        views.handle_panel(
            ClientMessage::State {
                state: UiSnapshot {
                    checked: checked_keys.clone(),
                    projects: vec!["nethall".into()],
                    ..UiSnapshot::default()
                },
            },
            &invocation,
        ).unwrap();
        // 同步选中 → 确认 → 弹目标浮层 → 页面就绪 → 用户确认（根级）
        host.answer_next_prompt(Some(&["ok"]));
        views.handle_panel(ClientMessage::SyncSelected, &invocation).unwrap();
        assert!(host.revealed_views().contains(&TARGET_VIEW.to_string()));
        views
            .handle(TARGET_VIEW, ViewEvent::Message(r#"{"op":"target-ready"}"#.into()), &invocation)
            .unwrap();
        views
            .handle(
                TARGET_VIEW,
                ViewEvent::Message(r#"{"op":"sync-target-chosen","selectedId":"","createSubDirectory":true}"#.into()),
                &invocation,
            )
            .unwrap();
        // 标绿的只能是 nethall 的端点（当前所选项目）
        let synced_keys: Vec<&String> = views
            .statuses
            .iter()
            .filter(|(_, s)| **s == SyncStatus::SYNCED)
            .map(|(k, _)| k)
            .collect();
        assert_eq!(synced_keys.len(), 1, "只有 nethall 端点被标记已同步");
        assert!(synced_keys[0].contains("nethall"), "标绿的是 nethall 模块端点: {synced_keys:?}");
        // 真正推送的 oplog 里只能出现 nethall 的请求（绝无 web 模块端点）
        let pushed = pushed.lock().unwrap();
        assert!(!pushed.is_empty(), "确有推送");
        let all_body: String = pushed.iter().map(|(_, b)| String::from_utf8_lossy(b).into_owned()).collect();
        assert!(all_body.contains("/api/nethall/ping"), "推送含 nethall 请求");
        assert!(!all_body.contains("/api/users/list"), "绝不含 web 项目端点: {all_body}");
        assert!(!all_body.contains("UserController"), "绝不含 web 项目集合: {all_body}");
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
    fn collection_choices_flatten_hierarchy_with_indent() {
        // c1 → c2 → c3 三级嵌套；c4 另一根；c5 父集合缺失按根处理（对齐 TargetPickerDialog 孤儿规则）
        let items = vec![
            SnapshotItem::collection("c1".into(), None, "API".into(), None),
            SnapshotItem::collection("c2".into(), Some("c1".into()), "Users".into(), None),
            SnapshotItem::collection("c3".into(), Some("c2".into()), "V1".into(), None),
            SnapshotItem::collection("c4".into(), None, "Auth".into(), None),
            SnapshotItem::collection("c5".into(), Some("missing".into()), "Orphan".into(), None),
        ];
        let choices = build_collection_choices(&items);
        let path = |id: &str| choices.iter().find(|c| c.id == id).expect("choice present");
        assert_eq!(path("c1").indent, 0);
        assert_eq!(path("c2").indent, 1);
        assert_eq!(path("c3").indent, 2);
        assert_eq!(path("c3").path, "API/Users/V1");
        assert_eq!(path("c4").indent, 0);
        assert_eq!(path("c4").path, "Auth");
        assert_eq!(path("c5").indent, 0, "孤儿集合按根层级展示");
        // 层级顺序：根在前，子紧随其后（与快照顺序一致）
        let ids: Vec<&str> = choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["c1", "c2", "c3", "c4", "c5"]);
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
