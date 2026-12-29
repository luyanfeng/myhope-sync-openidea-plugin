# Proposal: myhope-sync-port

## Why

IntelliJ 插件 `myhope-sync-plugin`（Kotlin/PSI，约 9200 行）把 Spring Boot 接口扫描成清单并增量同步到 MyHope Server，功能完整但依赖 IntelliJ 平台 API（PSI 解析、Swing 工具窗口、JBPopup 弹窗），无法在 OpenIDEA（Rust 内核、插件即 WASM 组件）中运行。需要把它 1:1 全量移植为 OpenIDEA 官方 Rust SDK 插件，让同一套 MyHope 同步能力在 OpenIDEA 中可用的同时，UI 视觉保持一致。

## What Changes

- 新建 Rust 插件工程 `myhope-sync-openidea-plugin`（OpenIDEA 官方 SDK，WASM 组件，`plugin.toml` 清单）。
- 自写 Java Controller 轻量解析器替代原 PSI 解析：识别 `@RestController/@Controller`、`@XxxMapping`、参数注解、`consumes`，并做复杂类型字段展开（枚举/集合/Map、JSON 骨架与模板、继承字段、`MediaType` 常量引用）与旧插件行为一致。
- 移植 MyHope 协议与同步编排：绑定/Token/工作空间/分支/快照/水位(`getOplogHead`)/增量 `pushOplog`（≤500/批、OCC 409 重试≤3、禁止全量推送）/auto-PR。
- 工具窗口用 html body 重写表格 UI，**视觉一致**（冻结列、复选框列、两行单元格圆角标签、同步状态底色、排序、列显隐/列宽持久化、过滤、全选反选、统计、CSV 导出）。
- 全局搜索做成自绘搜索（Ctrl+\\ 呼出内嵌搜索，拆词/大小写/模块限定/历史/分页/高亮/跳转源码）。
- 编辑器右键 Copy Full URL / Path / cURL / to JSON（含 `server.port` 解析）。
- 设置页（全局+项目级覆盖、绑定回写、中英文切换、日志级别）；API Token 存系统钥匙串（secrets）。
- 按项目隔离的持久化（工作空间/分支/扫描缓存/列设置/搜索历史）。
- 监听文件保存/变化事件触发重扫；启动即插件激活即可用。

## Capabilities

### New Capabilities
- `spring-controller-scan`: 扫描 Java/Spring Boot 项目的 Controller 注解与端点，解析路径/方法/参数/描述/复杂的请求体结构，产出与旧插件一致的端点模型（含跨文件类型字段展开）。
- `myhope-sync`: 把扫描结果按增量 oplog 协议同步到 MyHope 分支快照：绑定校验、工作空间/分支匹配与创建、水位对齐、OCC 并发重试、同步状态（SYNCED/MODIFIED/UNSYNCED）实时比对、auto-PR。
- `endpoint-browser-ui`: 在 OpenIDEA 中以 html 视图承载的工具窗口：接口表格（冻结列/复选框/两行标签/状态底色/排序/过滤/列显隐/列宽/统计）、目标选择、同步/刷新/检查动作、CSV 导出；以及全局自绘接口搜索（拆词/高亮/历史/分页/源码跳转）。
- `editor-endpoint-actions`: 编辑器内按光标所在 Spring 方法提供 Copy Full URL / Path / cURL / to JSON，并从模块配置解析 `server.port`。
- `sync-settings`: 插件的设置（serverUrl/Token/语言/日志级别/工作空间/分支/同步目标/auto-PR）全局与项目级合并覆盖、绑定信息回写分层、secrets 钥匙串存储、按项目隔离的持久化。

### Modified Capabilities
- 无（全新工程，无既有 spec）。

## Impact

- 新建工程 `~/IdeaProjects/lyf/ai/myhope-sync-openidea-plugin`：`plugin.toml`、`Cargo.toml`、`src/`（命令、视图、解析、协议、服务、设置、工具窗口 html、i18n）、`web/`（html/js/css 资源）、`settings.schema.json`、`locales/`。
- 服务端契约不变：myhope-pr-server `/pr-api/` REST（`X-API-Token` + `X-MyHope-Instance-ID`，三层隔离 access_instance_id / user_app_id / workspace_id）。
- 依赖：OpenIDEA Rust SDK（`openidea-plugin` crate，WIT `openidea:plugin@1.27.0`）、`serde`/`serde_json`/`sha2`/`regex`。
- 原 IntelliJ 插件 `myhope-sync-plugin` 保留不动，作为行为对照基准。
