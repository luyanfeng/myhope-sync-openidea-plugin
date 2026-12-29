# Design

## Context

新插件是 OpenIDEA 代码插件：`plugin.toml` 清单 + WASM 组件（官方 Rust SDK，WIT `openidea:plugin@1.27.0`）。服务端契约与旧 IntelliJ 插件完全一致（myhope-pr-server `/pr-api/`）。旧插件约 9200 行，逻辑可分四块平移：模型/协议（纯数据+REST）、Spring 解析（PSI → 需自写）、同步编排（纯逻辑）、UI（Swing → html 视图 + 声明式交互）。平台约束：代码在 WASM 沙箱、单实例内存、命令 5s/任务 60s 预算、能力需声明授权、视图由 `view-provider` 导出渲染 html body。

## Goals / Non-Goals

**Goals:**
- 用 html body 承载工具窗口表格与自绘搜索，实现与旧插件视觉一致（冻结列、两行标签、状态底色、列显隐/列宽、过滤排序、全选反选、统计、CSV）。
- Java 解析器在 WASM 内自写，产出与旧 PSI 解析一致的端点模型（含跨文件类型字段展开、JSON 骨架/模板）。
- 同步协议 1:1：增量 pushOplog、OCC 重试≤3、服务端实时状态比对、auto-PR、绑定分层回写。
- 设置：schema 生成页 + secrets 密钥 + 全局/项目级覆盖 + 按项目隔离持久化。

**Non-Goals:**
- 不支持 Kotlin Controller（与旧插件一致，仅 Java）。
- 不做全量推送/导入类接口（维持只走 pushOplog 的约束）。
- 不实现旧插件中已删除的本地 hash 式同步状态（以服务端比对为唯一口径）。
- 不迁移旧插件的 Gradle/JetBrains 打包发布链路（OpenIDEA 用 `openidea-plugin build`）。

## Decisions

**D1. 工程结构（模块划分）**
```
src/
  lib.rs                 // register_plugin!(Main, views, ...)
  command.rs             // 命令分发（search/sync/refresh/check/export/copy...）
  spring/
    parser.rs            // Java Controller 轻量解析（注解/路径/参数/consumes）
    java_type.rs         // 跨文件类型字段展开（枚举/集合/Map/继承/常量引用/JSON 骨架模板）
    model.rs             // SpringEndpoint/ControllerGroup/EndpointParameter
  sync/
    client.rs            // MyHopeClient（host::fetch + net.http:setting 授权）
    converter.rs         // toSnapshotItems/buildOps/SHA-256 id/内容比对
    service.rs           // SyncService 编排（绑定→工作空间→分支→水位→快照→分批 push→OCC→PR）
    model.rs             // MyHope 数据契约（serde snake_case）
  view/
    panel.rs             // view-provider：工具窗口 html + ViewEvent 处理
    search.rs            // 自绘搜索（防抖/拆词/高亮/历史/分页）
    target.rs            // 目标选择对话框
    ui_text.rs           // i18n 文案
  settings.rs            // schema 读取 + 全局/项目级合并 + 绑定回写 + 项目持久化
  clipboard.rs           // 剪贴板封装
  port.rs                // server.port 解析
web/
  panel.html panel.css panel.js   // 工具窗口表格
  search.html search.css search.js // 自绘搜索
```

**D2. Java 解析不用完整 AST，按需懒解析**
不用 `tree-sitter`/`syn` 之类的完整解析（WASM 体积与编译复杂度高），改用手写扫描器：按行/词法识别注解与方法签名即可覆盖 Spring 模式；复杂类型字段展开在命中 `@RequestBody`/复杂参数时才按 import/包名定位目标类型文件二次读取。理由：Spring 注解结构高度规整，完整 AST 是过度工程；懒加载保证大项目扫描可接受。风险 → 用旧插件 fixture 样例做逐条对照单测兜底。

**D3. 工具窗口 UI 用 html body（Body::Html），不用声明式 Table**
声明式 `Table` 只有纯文本单元格（`rows: list<list<string>>`），无法表达冻结列、两行圆角标签、状态底色、列宽拖拽持久化——需求不允许。因此选 `Body::Html`：Rust 侧渲染全文 HTML（一次 `render` 返回 html 字符串），前端 `<script>` 通过 `openidea.postMessage` 上报点击/勾选/排序/过滤/列显隐/列宽/单元格复制，Rust 侧 `ViewEvent::Message` 处理后 `host::refresh_view` 重渲。理由：视觉 1:1；代价是表格交互全走消息往返，需限制每次渲染只出当前视图/pages 数据避免 16 MiB 限制与卡顿。

**D4. 自绘搜索用独立工具窗口承载，不用 Search Everywhere**
用户已明确坚持自绘内嵌搜索。OpenIDEA 无 JBPopup 类自由悬浮窗，故搜索 UI 用 `Body::Html` 专属视图（或同一视图切换）承载：防抖在 Rust 侧用 `host::schedule` 定时器（250ms~24h、可取消），输入消息触发后台任务重解析过滤，结果分页追加。历史持久化走项目 key 前缀 storage。

**D5. 网络授权用 `net.http:setting:<serverUrl>`（+ HTTPS 对应 `net:setting:`）**
MyHope 地址由用户填，无法在 manifest 写死 host，正对应平台 `net.http:setting:<key>`/`net:setting:<key>` 能力：用户在设置里填 serverUrl 时被授权一次，此后 host 按该设置值放行。请求体经 `host::fetch`（Header/Query/Body 与旧插件一致），Token 用 secrets 的 `{{secret:api-token}}` 占位。

**D6. 状态与 id 生成 1:1 平移**
`generateEntityId` = SHA-256 前 12 hex（`hc_`/`hr_`/`br_` 前缀，目标目录后缀 `@<targetId>`|`@root`）；`buildOps` 的匹配语义（request 按 method+fullPath 在同一 parent 集合内、collection 按 title、陈旧实体 update 不新建/删/移、拓扑排序父先子后、`server_max_seq` 409 重推、≤500/批、禁 move/delete）逐行对照旧 `MyHopeDataConverter`/`SyncService` 平移，用其集成测试思路（真实服务端只读拉快照跑 buildOps 断言）验证。

**D7. 设置分层**
用 schema 生成设置页；Rust 侧 `host::setting`* 读取（项目覆盖全局）。绑定回写、实例 ID、用户标识、扫描缓存/列设置/历史等非 schema 敏感数据走 `host::storage`，key 加项目 root hash 前缀实现按项目隔离（D1 中 settings.rs 统一封装）。

## Risks / Trade-offs

- [自写 Java 解析器与 PSI 行为差异] → 建立旧插件 fixture 对照单测集（枚举/集合/Map/继承/常量引用/数组路径/消耗者数组/内部类），每个 fixture 断言旧插件输出 == 新插件输出。
- [html 表格视图体积与渲染性能] → 渲染只返当前可视页 + 滚动/翻页再取；消息往返只传小对象（行号/列号/状态差量），避免整表重传；超 16 MiB 限制前分页。
- [`net.http:setting` 只认 HTTP、HTTPS 需另声明] → manifest 同时声明 `net.http:setting:<serverUrl>` 与 `net:setting:<serverUrl>`；serverUrl 默认 `http://localhost:3462`。
- [跨文件类型解析的性能（全项目读文件）] → 仅命中复杂类型参数时按需读目标文件 + 缓存类型→字段结果（per scan 生命周期），限制展开深度（骨架/模板 4、字段名 3）。
- [OpenIDEA 插件平台为预览版，API 可能演进] → 锁定 `engines.openidea = "^1.27"`，WIT 冻结实现，不追踪 main。
- [全局搜索无悬浮窗，体验与原 Ctrl+\ 有差异] → 用户已接受自绘工具窗口方案；跳转源码用 `host::open_location` 保住核心价值。

## Migration Plan

新插件与旧插件并存，不删旧工程。验证路径：阶段式（协议→解析→UI→搜索），每阶段 `openidea-plugin build` + link 到 OpenIDEA 手动验收；同步逻辑复用真实服务端只读集成测试。发布走 OpenIDEA 打包/签名（`openidea-plugin pack`），与 JetBrains Marketplace 链路无关。

## Open Questions

- MyHope 服务端当前是否仍可连接、测试账号/工作空间/分支是否可用（影响阶段 2 集成验证）——不改变规格/架构，实施时确认即可。
