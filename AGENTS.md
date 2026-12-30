# AGENTS.md

MyHope Sync —— OpenIDEA（Rust SDK/WASM）插件工程，旧 IntelliJ 插件的 1:1 移植。

## 项目是什么

扫描 Spring Boot（Java）Controller 端点，增量同步到 MyHope Server 分支快照；工具窗口表格 + 自绘全局搜索。
服务端契约见 `README.md` 与 `openspec/changes/myhope-sync-port/`。

## 常用命令

```bash
CARGO_BUILD_JOBS=10 cargo test --lib   # 原生单测（纯逻辑 + MockHost 集成）
openidea-plugin build .                # 构建 dist/plugin.wasm
openidea-plugin check .                # 清单/能力校验
openidea-plugin pack . --out dist/myhope-sync.oiplugin   # 打包安装产物（默认写当前目录，须 --out 指定）
openidea-plugin link                   # 链接到 OpenIDEA 调试
```

## 架构约定

- 纯逻辑层（spring / myhope / sync / action）不依赖 host，native 下可全量单测；
  所有 host 调用（fetch / storage / view / event）只出现在 lib.rs、settings.rs、sync/service.rs、views/。
- 协议层 1:1 移植旧插件，**禁止**改契约：增量 `pushOplog`（≤500/批、OCC 409 重试 ≤3）、禁止全量推送、
  绑定 `X-API-Token` + `X-MyHope-Instance-ID`、三层隔离鉴权。
- 同步状态以**服务端快照比对为准**（SYNCED/MODIFIED/UNSYNCED），不做本地 hash 式状态。
- WEB 资源（html/css/js）与文案（中英文）内嵌在 `src/views/assets.rs` / `i18n.rs`，不建独立 web/locales 目录。
- **例外**：搜索弹窗是 `[[contributes.dialogs]]`（平台要求 `web` 必填且必须是包内静态 `.html` 文件），
  其页面壳位于 `web/search.html`（唯一静态文件）；Rust 侧逻辑/文案仍以此为准，页面只收 boot/结果消息。
- 业务逻辑出错必抛/显式通知，不写降级/静默吞错。

## 需求规模与执行路径

- S：单文件小改 → 直接改。
- M：多文件单一模块 → 规划后实施。
- L / 接口变更 / 跨模块 → OpenSpec（`openspec/changes/`）。
- 本仓库为「移植旧插件」目标下的独立工程，改动须以旧插件 `myhope-sync-plugin` 行为为对照基准。

## 验证

- 提交前必须 `cargo test --lib` 全绿 + `openidea-plugin build` 通过。
- 涉及同步链路的行为变更优先用 `examples/integration_check.rs` 对真实服务端验证（只读 Phase A 先行）。
- 不生成 Java 测试；单测只写 Rust（MockHost 注入式）。
