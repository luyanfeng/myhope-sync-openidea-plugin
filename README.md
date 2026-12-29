# MyHope Sync（OpenIDEA 插件）

把 Spring Boot（Java）Controller 的 REST 端点扫描成清单，增量同步到 MyHope Server 分支快照，
并在 OpenIDEA 中以工具窗口呈现接口表格与自绘全局搜索。本项目是旧 IntelliJ 插件
`myhope-sync-plugin`（Kotlin/PSI）的 **1:1 Rust 移植**，同一套 MyHope 同步能力在 OpenIDEA
（Rust 内核，插件即 WASM 组件）中可用，UI 视觉保持一致。

服务端契约与旧插件完全一致（myhope-pr-server `/pr-api/`，`X-API-Token` + `X-MyHope-Instance-ID`，
三层隔离 `access_instance_id` / `user_app_id` / `workspace_id`）。

## 功能

- **Spring Controller 扫描**：自写轻量 Java 解析器（替代 PSI）识别 `@RestController/@Controller`、
  `@XxxMapping`、参数注解、`consumes`，并对复杂请求体做类型字段展开（枚举/集合/Map、JSON 骨架与模板、
  继承字段、`MediaType` 常量引用），产出与旧插件一致的端点模型。
- **同步编排**：绑定校验 → 工作空间 → 分支匹配/创建 → 快照 → 水位（`getOplogHead`）→ 增量
  `pushOplog`（≤500/批、OCC 409 重试 ≤3、禁止全量推送）→ auto-PR；可选按目标集合子目录同步。
- **检查同步**：拉服务端当前快照，逐端点比对内容，标出 `SYNCED / MODIFIED / UNSYNCED`。
- **工具窗口**（html body 视图）：冻结序号+复选框列、两行圆角标签单元格、状态底色、列显隐/列宽持久化、
  排序、过滤、全选反选、统计；目标选择（工作空间/分支）与 CSV 导出（UTF-8 BOM + 转义）。
- **全局搜索**（`Ctrl+\`）：拆词 AND / 大小写 / 模块限定 / 历史回溯 / 分页 / 命中高亮 / 源码跳转。
- **编辑器右键**：Copy Full URL / Path / cURL / to JSON（解析 `server.port`）。
- **事件响应**：订阅 `file-saved` / `files-changed`（限 `**/*.java` 与 `application*.yml/yaml/properties`），
  保存 Java 文件后自动重扫并刷新视图。
- **设置**：`serverUrl` / 语言 / 日志级别 / 子目录 / auto-PR / PR 目标分支（全局 + 项目级覆盖）；
  API Token 存系统钥匙串（secrets），绑定信息按项目隔离持久化。

## 技术栈

- OpenIDEA 官方 Rust SDK（`openidea-plugin` crate，WIT `openidea:plugin@1.27.0`），编译为
  `wasm32-wasip2` 组件；`serde` / `serde_json` / `sha2` / `percent-encoding`。
- 模块划分：

```
src/
  lib.rs                 // register_plugin!(Main, views)：命令分发（open-panel / global-search /
                         //   copy-* / rebind-myhope）+ activate 订阅事件 + handle_events 重扫
  action/endpoint_url.rs // Copy 动作纯逻辑（光标定位方法、端口解析、URL/curl/JSON 模板）
  settings.rs            // 设置访问层（host::setting + storage 持久化 + secrets、绑定回写）
  spring/
    scanner.rs           // 轻量 Java 源码扫描器（PSI 替代）
    parser.rs            // Controller 组装层（注解/路径/参数/JSON 骨架模板/类型索引）
  myhope/
    client.rs            // MyHopeClient（host::fetch + net.http:setting 授权）
    converter.rs         // toMyHopeRequest / toSnapshotItems / buildOps / 内容比对
  sync/
    model.rs             // MyHope 数据契约（serde snake_case、SHA-256 id）
    bridge.rs            // spring parser → sync model 桥接（勾选过滤/controller_groups）
    service.rs           // SyncService 编排 + check_sync_statuses + 绑定/重绑
  views/
    mod.rs               // 视图装配与动作分发（同步/检查/导出/目标选择/搜索）
    panel.rs             // 工具窗口 html 渲染与右键复制文本
    search.rs / store.rs // 自绘搜索、按项目隔离的持久化
    assets.rs / i18n.rs  // 内嵌 html 资源、中英文文案
```

## 构建与测试

需要 `wasm32-wasip2` target 与 `openidea-plugin` 工具（`cargo install --locked
--git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin`）。

```bash
# 原生单测（纯逻辑 + MockHost 集成）
CARGO_BUILD_JOBS=10 cargo test --lib

# 构建 WASM 插件产物（dist/plugin.wasm）
openidea-plugin build .
```

真实服务端端到端验证：`examples/integration_check.rs`（native TcpStream，`MYHOPE_TOKEN` 等
环境变量）。集成验证覆盖：Phase A 只读（bind/tokenInfo/工作空间/分支/水位/拉 main 快照 + 本地
buildOps 断言），Phase B 端到端同步到独立新分支（首次创建集合+请求、回读校验、二次同步幂等）。

## 安装与使用

1. `openidea-plugin link` 链接到 OpenIDEA（需先完成 `openidea-plugin build`）。
2. 设置页配置 `serverUrl`（MyHope Server 地址）与 API Token（secrets）。
3. 打开工具窗口「MyHope Sync」：扫描 → 勾选端点 → 同步；「检查同步」查看状态；
   「设置」选择目标工作空间/分支；导出 CSV。
4. 编辑器右键单点端点可 Copy Full URL / Path / cURL / to JSON。

## 文档

- 需求/设计/规格：`openspec/changes/myhope-sync-port/`（proposal / design / specs / tasks）。
- 行为对照基准：旧 IntelliJ 插件 `myhope-sync-plugin`（保留不动）。
