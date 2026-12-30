//! MyHope Sync —— OpenIDEA 插件。
//!
//! 扫描 Spring Boot（Java）Controller，把 REST 端点同步到 MyHope Server 分支快照。
//! 协议层（myhope/sync/spring）为纯逻辑，native 下用 cargo test 全量单测；
//! 生产编译为 wasm32-wasip2，由 `openidea-plugin build` 产出 dist/plugin.wasm。
//!
//! UI 层（`views`）：把旧 IntelliJ 插件的工具窗口与全局搜索移植为 Html-body view，
//! Rust 侧持有状态与持久化，页面只发操作意图。

pub mod action;
pub mod myhope;
pub mod settings;
pub mod spring;
pub mod sync;
pub mod views;

use openidea_plugin::{
    Error, Event, EventKind, Invocation, NotificationLevel, Plugin, host, register_plugin,
    views::{View, ViewEvent, Viewport, Views},
};
use views::{MyHopeViews, PANEL_VIEW};
#[cfg(test)]
use views::SEARCH_VIEW;
use crate::views::panel::CopyKind;

#[derive(Default)]
pub struct Main {
    views: MyHopeViews,
}

impl Plugin for Main {
    fn activate(&mut self, _ctx: &openidea_plugin::Context) -> Result<(), Error> {
        // 订阅文件保存/内容变化：任一工程下 Java/配置变更都触发重扫刷新面板。
        host::subscribe(EventKind::FileSaved)?;
        host::subscribe(EventKind::FilesChanged)?;
        let globs: &[&str] = &["**/*.java", "**/application*.yml", "**/application*.yaml", "**/application*.properties"];
        host::subscribe_paths("file-saved", globs)?;
        host::subscribe_paths("files-changed", globs)?;
        Ok(())
    }

    fn run_command(&mut self, id: &str, ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "open-panel" => {
                host::reveal_view(PANEL_VIEW)?;
                Ok(None)
            }
            "global-search" => {
                // 全局接口搜索：弹出 Search Everywhere 式浮层（复刻旧插件 EndpointSearchPopup）。
                self.views.reveal_search()?;
                Ok(None)
            }
            "copy-full-url" => {
                self.views.copy_at_editor(ctx, CopyKind::Url)?;
                Ok(None)
            }
            "copy-path" => {
                self.views.copy_at_editor(ctx, CopyKind::Path)?;
                Ok(None)
            }
            "copy-curl" => {
                self.views.copy_at_editor(ctx, CopyKind::Curl)?;
                Ok(None)
            }
            "copy-to-json" => {
                self.views.copy_at_editor(ctx, CopyKind::Json)?;
                Ok(None)
            }
            "rebind-myhope" => match crate::sync::service::rebind_binding() {
                Ok(message) => {
                    host::notify(NotificationLevel::Info, "MyHope Sync", &message);
                    Ok(None)
                }
                Err(e) => {
                    host::notify(NotificationLevel::Error, "MyHope Sync", &e);
                    Ok(None)
                }
            },
            // 设置页动作按钮：验证 API Token 并建立/恢复绑定（旧插件「验证并连接」）
            "verify-myhope" => {
                self.views.verify_connection()?;
                Ok(None)
            }
            // 设置页动作按钮：选择同步目标（工作空间 + 分支）
            "pick-sync-target" => {
                self.views.choose_sync_target()?;
                Ok(None)
            }
            // 打开插件自绘设置面板（复刻旧插件设置页 UI 与行为）
            "open-settings" => {
                host::reveal_view(views::SETTINGS_VIEW)?;
                Ok(None)
            }
            _ => Err(format!("unknown command {id}").into()),
        }
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        let relevant = events.iter().any(|event| match event {
            Event::FileSaved(_) | Event::FilesChanged(_) => true,
            _ => false,
        });
        if relevant {
            // 事件批次里包含工程变化时才重扫；失败不静默，交 handle 层不上抛
            if let Err(e) = self.views.refresh_after_project_change(ctx) {
                host::notify(
                    NotificationLevel::Error,
                    "MyHope Sync",
                    &format!("重扫失败: {e}"),
                );
            }
        }
    }
}

impl Views for Main {
    fn render(&mut self, view: &str, viewport: Option<Viewport>, ctx: &Invocation) -> Result<View, Error> {
        self.views.render(view, viewport, ctx)
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        self.views.handle(view, event, ctx)
    }
}

register_plugin!(Main, views);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::views::panel::CopyKind;
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::views::Body;
    use openidea_plugin::{Event, EventKind, FilesChanged};

    fn mock_project() -> MockHost {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "editor.write",
            "clipboard",
            "events",
            "secrets",
            "storage",
            "net:*",
        ]);
        host.add_file(
            "web/src/main/java/com/example/api/UserController.java",
            r#"
package com.example.api;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/users")
public class UserController {
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }

    @PostMapping("/create")
    public String create(@RequestBody String body) { return null; }
}
"#,
        );
        host.add_file("web/pom.xml", "<project/>");
        host
    }

    #[test]
    fn smoke_commands() {
        let host = MockHost::install();
        let mut plugin = Main::default();
        plugin.run_command("open-panel", &host.invocation(), None).unwrap();
        assert!(host.revealed_views().contains(&PANEL_VIEW.to_string()));
        // global-search 弹出搜索弹窗（dialog popup），揭示的是 myhope-search-dialog。
        plugin.run_command("global-search", &host.invocation(), None).unwrap();
        assert!(host.revealed_views().contains(&SEARCH_VIEW.to_string()));
    }

    #[test]
    fn panel_view_renders_html_body() {
        let _host = MockHost::install();
        let mut plugin = Main::default();
        let view = plugin.render(PANEL_VIEW, None, &_host.invocation()).unwrap();
        let Body::Html(html) = view.body else { panic!("expected Html body") };
        assert!(html.contains("__MYHOPE__"));
        assert!(html.contains("row-actions"));
        assert!(html.contains("row-filter"));
        assert!(html.contains("row-batch"));
    }

    #[test]
    fn unknown_command_is_an_error() {
        let _host = MockHost::install();
        let mut plugin = Main::default();
        assert!(plugin.run_command("nope", &_host.invocation(), None).is_err());
    }

    #[test]
    fn activate_subscribes_file_events() {
        let host = MockHost::install();
        let mut plugin = Main::default();
        plugin.activate(&host.context("luyanfeng.myhope-sync")).unwrap();
        // 已订阅 file-saved / files-changed 事件并有路径过滤
        assert!(host.subscriptions().contains(&EventKind::FileSaved));
        assert!(host.subscriptions().contains(&EventKind::FilesChanged));
        let subs = host.path_subscriptions();
        assert!(
            subs.contains_key("file-saved") && subs.contains_key("files-changed"),
            "subs: {subs:?}"
        );
    }

    #[test]
    fn handle_events_rescans_after_file_change() {
        let host = mock_project();
        let mut plugin = Main::default();
        let invocation = host.invocation();
        // 先渲染（初始化 scan）
        plugin.render(PANEL_VIEW, None, &invocation).unwrap();
        // 文件变更事件 → 触发重扫并刷新两个视图
        plugin.handle_events(
            &[Event::FilesChanged(FilesChanged {
                project: Some("/project".into()),
                generation: Some(1),
                created: vec![],
                modified: vec!["/project/web/src/main/java/com/example/api/UserController.java".into()],
                removed: vec![],
            })],
            &invocation,
        );
        assert!(host.refreshed_views().contains(&PANEL_VIEW.to_string()));
        // 搜索弹窗是静态页：不参与 refresh（打开时自行再扫描）。
        assert!(!host.refreshed_views().contains(&SEARCH_VIEW.to_string()));
    }

    #[test]
    fn handle_events_ignores_unrelated_events() {
        let host = mock_project();
        let mut plugin = Main::default();
        let invocation = host.invocation();
        plugin.handle_events(&[Event::Scheduled], &invocation);
        // 不相关事件不重扫
        assert!(!host.refreshed_views().contains(&PANEL_VIEW.to_string()));
    }

    #[test]
    fn copy_at_editor_copies_then_notifies() {
        let host = mock_project();
        host.open_editor(
            "/project/web/src/main/java/com/example/api/UserController.java",
            "java",
            r#"
package com.example.api;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/users")
public class UserController {
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }
}
"#,
            &[(9, 0, 9, 0)],
        );
        let mut plugin = Main::default();
        let invocation = host.invocation();
        // 先保证 scan 填充
        plugin.render(PANEL_VIEW, None, &invocation).unwrap();
        plugin
            .run_command("copy-full-url", &invocation, None)
            .unwrap();
        let text = host.clipboard().expect("应有剪贴板内容");
        assert!(text.contains("/api/users/list"), "{text}");
        assert!(text.contains("page={page}"), "{text}");
    }

    #[test]
    fn copy_command_without_editor_is_an_error() {
        let host = mock_project();
        let mut plugin = Main::default();
        let invocation = host.invocation();
        // 未打开编辑器
        assert!(plugin.run_command("copy-path", &invocation, None).is_err());
    }

    #[test]
    fn copy_kind_dispatch_path_and_curl() {
        let host = mock_project();
        host.open_editor(
            "/project/web/src/main/java/com/example/api/UserController.java",
            "java",
            r#"
package com.example.api;

import org.springframework.web.bind.annotation.*;

@RestController
@RequestMapping("/api/users")
public class UserController {
    @GetMapping("/list")
    public String list(@RequestParam("page") Integer page) { return null; }
}
"#,
            &[(9, 0, 9, 0)],
        );
        let mut plugin = Main::default();
        let invocation = host.invocation();
        plugin.render(PANEL_VIEW, None, &invocation).unwrap();
        plugin.run_command("copy-path", &invocation, None).unwrap();
        let path_text = host.clipboard().expect("应有剪贴板内容");
        assert_eq!(path_text, "/api/users/list");
        plugin.run_command("copy-curl", &invocation, None).unwrap();
        let curl_text = host.clipboard().expect("应有剪贴板内容");
        assert!(curl_text.contains("curl -X GET"), "{curl_text}");
    }

    #[test]
    fn rebind_command_notifies_success_or_error() {
        // 缺少配置 → 报错通知（不 panic）
        let host = MockHost::install().with_capabilities(&["secrets", "storage"]);
        let mut plugin = Main::default();
        plugin.run_command("rebind-myhope", &host.invocation(), None).unwrap();
        assert!(!host.notifications().is_empty());
    }

    /// 带 serverUrl + token + 网络能力的在线 mock。
    fn mock_online() -> MockHost {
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
        host
    }

    #[test]
    fn verify_myhope_command_binds_and_persists() {
        let host = mock_online();
        host.on_fetch(|req| {
            let is_bind = req.url.contains("/bind-myhope");
            let body = if is_bind {
                br#"{"ok":true,"access_instance_id":"acc_cmd","user_app_id":"app_cmd"}"#.to_vec()
            } else {
                // token-info 未绑定 → 触发 bind
                br#"{"valid":false}"#.to_vec()
            };
            Ok(openidea_plugin::HttpResponse { status: 200, headers: vec![], body })
        });
        let mut plugin = Main::default();
        plugin.run_command("verify-myhope", &host.invocation(), None).unwrap();
        assert_eq!(settings::access_instance_id(), "acc_cmd");
        assert_eq!(settings::user_app_id(), "app_cmd");
    }

    #[test]
    fn pick_sync_target_command_chooses_workspace_and_branch() {
        let host = mock_online();
        host.on_fetch(|req| {
            let url = req.url.as_str();
            if url.contains("/bind-myhope") {
                return Ok(openidea_plugin::HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: br#"{"ok":true,"access_instance_id":"acc_pick","user_app_id":"app_pick"}"#.to_vec(),
                });
            }
            if url.contains("/auth/token-info") {
                return Ok(openidea_plugin::HttpResponse { status: 200, headers: vec![], body: br#"{"valid":false}"#.to_vec() });
            }
            if url.contains("/workspaces") {
                return Ok(openidea_plugin::HttpResponse { status: 200, headers: vec![], body: br#"[{"id":"ws_1","name":"Web Team","is_default":true},{"id":"ws_2","name":"App Team","is_default":false}]"#.to_vec() });
            }
            if url.contains("/branches") {
                return Ok(openidea_plugin::HttpResponse { status: 200, headers: vec![], body: br#"{"items":[{"id":"br_1","name":"main","is_primary":true},{"id":"br_2","name":"dev","is_primary":false}]}"#.to_vec() });
            }
            Ok(openidea_plugin::HttpResponse { status: 404, headers: vec![], body: vec![] })
        });
        let mut plugin = Main::default();
        let invocation = host.invocation();
        // 两步选择：工作空间 ws_1 → 分支 br_1
        host.answer_next_prompt(Some(&["ws_1"]));
        host.answer_next_prompt(Some(&["br_1"]));
        plugin.run_command("pick-sync-target", &invocation, None).unwrap();
        assert_eq!(settings::project_workspace_id(), "ws_1");
        assert_eq!(settings::project_branch_id(), "br_1");
        assert_eq!(settings::project_branch_name(), "main");
    }


    #[test]
    fn copy_kind_from_str_roundtrip() {
        assert_eq!(CopyKind::from_str("url"), Some(CopyKind::Url));
        assert_eq!(CopyKind::from_str("path"), Some(CopyKind::Path));
        assert_eq!(CopyKind::from_str("curl"), Some(CopyKind::Curl));
        assert_eq!(CopyKind::from_str("json"), Some(CopyKind::Json));
        assert_eq!(CopyKind::from_str("nope"), None);
    }
}
