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
    Error, Invocation, Plugin, host, register_plugin,
    views::{View, ViewEvent, Viewport, Views},
};
use views::{MyHopeViews, PANEL_VIEW, SEARCH_VIEW};

#[derive(Default)]
pub struct Main {
    views: MyHopeViews,
}

impl Plugin for Main {
    fn run_command(&mut self, id: &str, _ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            "open-panel" => {
                host::reveal_view(PANEL_VIEW)?;
                Ok(None)
            }
            "global-search" => {
                host::reveal_view(SEARCH_VIEW)?;
                Ok(None)
            }
            "copy-full-url" | "copy-path" | "copy-curl" | "copy-to-json" => {
                Ok(Some(format!("cmd {id} (not implemented yet)")))
            }
            _ => Err(format!("unknown command {id}").into()),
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
    use openidea_plugin::mock::MockHost;
    use openidea_plugin::views::Body;

    #[test]
    fn smoke_commands() {
        let host = MockHost::install();
        let mut plugin = Main::default();
        plugin.run_command("open-panel", &host.invocation(), None).unwrap();
        assert!(host.revealed_views().contains(&PANEL_VIEW.to_string()));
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
        assert!(html.contains("toolbar"));
    }

    #[test]
    fn unknown_command_is_an_error() {
        let _host = MockHost::install();
        let mut plugin = Main::default();
        assert!(plugin.run_command("nope", &_host.invocation(), None).is_err());
    }
}
