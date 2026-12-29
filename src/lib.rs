//! MyHope Sync —— OpenIDEA 插件。
//!
//! 扫描 Spring Boot（Java）Controller，把 REST 端点同步到 MyHope Server 分支快照。
//! 协议层（myhope/sync/spring）为纯逻辑，native 下用 cargo test 全量单测；
//! 生产编译为 wasm32-wasip2，由 `openidea-plugin build` 产出 dist/plugin.wasm。

pub mod action;
pub mod myhope;
pub mod settings;
pub mod spring;
pub mod sync;

use openidea_plugin::{Error, Invocation, NotificationLevel, Plugin, host, register_plugin};

#[derive(Default)]
pub struct Main;

impl Plugin for Main {
    fn run_command(&mut self, id: &str, _ctx: &Invocation, _arg: Option<&str>) -> Result<Option<String>, Error> {
        match id {
            // task 1.5 冒烟：全部已声明命令先行接通（临时实现，任务 4 替换为完整逻辑）。
            "open-panel" | "global-search" => {
                host::notify(NotificationLevel::Info, "MyHope Sync", &format!("cmd {id} hit"));
                Ok(None)
            }
            "copy-full-url" | "copy-path" | "copy-curl" | "copy-to-json" => {
                Ok(Some(format!("cmd {id} (not implemented yet)")))
            }
            _ => Err(format!("unknown command {id}").into()),
        }
    }
}

register_plugin!(Main);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn smoke_commands() {
        let host = MockHost::install();
        let mut plugin = Main::default();
        plugin.run_command("open-panel", &host.invocation(), None).unwrap();
        assert!(!host.notifications().is_empty());
    }
}
