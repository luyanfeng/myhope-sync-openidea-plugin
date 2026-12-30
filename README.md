<div align="center">

# MyHope Sync

**把 Spring Boot 接口同步到 MyHope Server 的 OpenIDEA 插件**
Scan Spring Boot (Java) controllers → sync REST endpoints to your MyHope Server branch snapshot.

[![OpenIDEA](https://img.shields.io/badge/OpenIDEA-%5E1.26-blueviolet)](https://openidea.sh)
[![Language](https://img.shields.io/badge/language-Rust%20(WASI)-orange)](https://www.rust-lang.org)
[![Type](https://img.shields.io/badge/type-WASM%20component-8B5CF6)](https://component-model.bytecodealliance.org)
[![Release](https://img.shields.io/github/v/release/luyanfeng/myhope-sync-openidea-plugin?color=green)](https://github.com/luyanfeng/myhope-sync-openidea-plugin/releases)
[![Tests](https://img.shields.io/badge/tests-160%20passed-success)]()

> 本项目是旧 IntelliJ 插件 `myhope-sync-plugin`（Kotlin / PSI）的 **1:1 Rust 移植**——同一套 MyHope
> 同步能力，在 OpenIDEA（Rust 内核、插件即 WASM 组件）中可用，UI 视觉保持一致，服务端契约完全不变。

</div>

---

## ✨ 特性速览

| 领域 | 能力 |
|------|------|
| 🔍 **扫描** | 自写轻量 Java 解析器（替代 PSI）识别 `@RestController` / `@Controller`、`@XxxMapping`、参数注解与 `consumes`；对复杂请求体做类型字段展开（枚举 / 集合 / Map、JSON 骨架与模板、继承字段、`MediaType` 常量引用） |
| 🔄 **同步** | 绑定校验 → 目标集合选择 → 分支匹配/创建 → 快照 → 水位 `getOplogHead` → 增量 `pushOplog`（≤500/批、OCC 409 重试 ≤3、禁止全量推送）→ auto-PR；可选按项目名生成子目录 |
| ✅ **检查** | 拉服务端快照逐端点比对，标记 `SYNCED / MODIFIED / UNSYNCED` |
| 🖥️ **工具窗口** | 接口表格（冻结序号 / 复选框列、**列宽拖拽**、列显隐、排序、过滤、全选反选、统计）、三行工具区、状态底色、CSV 导出（UTF-8 BOM + 转义） |
| 🔎 **全局搜索** | `Ctrl+\` 呼出：拆词 AND / 大小写 / 模块限定 / 历史回溯 / 分页 / 命中高亮 / 源码跳转 |
| 🖱️ **编辑器右键** | Copy Full URL / Path / cURL / to JSON（自动解析 `server.port`），仅 Spring 方法可见 |
| ⚙️ **设置** | `serverUrl` / 语言 / 日志级别 / 子目录 / auto-PR / PR 目标分支；Token 存系统钥匙串（secrets），绑定按项目隔离 |

## 📦 安装

**方式一：OpenIDEA 插件市场（推荐）**
打开 **设置 › 插件 › 插件市场**，搜索 `MyHope Sync` 一键安装。

**方式二：从 GitHub Release 安装**
下载 [`luyanfeng.myhope-sync-0.1.0.oiplugin`](https://github.com/luyanfeng/myhope-sync-openidea-plugin/releases)，
在 **设置 › 插件** 齿轮菜单 → *Install Plugin from Package File…* 选择该文件。

**方式三：本地开发链接**
```bash
openidea-plugin build .
openidea-plugin link     # 链接到 OpenIDEA 调试
```

## 🚀 快速上手

1. **配置连接**：打开 **MyHope Sync: Open Settings**，填 `serverUrl`（MyHope Server 地址）与 **API Token**（`api-tok_...`，存钥匙串，不落明文）。
2. **打开面板**：命令面板运行 **MyHope Sync: Open Tool Window**。
3. **扫描**：点工具栏 **刷新**，工作区中的 Spring Controller 端点即被扫描上表。
4. **同步**：勾选端点 → **同步选中** → 选择目标集合/分支 → 确认；或 **检查同步状态** 拉取服务端快照比对。

> 保存 Java 文件后视图自动重扫刷新（订阅 `file-saved` / `files-changed`）。

## 📊 同步状态

| 状态 | 含义 |
|------|------|
| `SYNCED` | 端点内容与服务端快照一致（绿底） |
| `MODIFIED` | 服务端快照存在但内容有差异（蓝底） |
| `UNSYNCED` | 服务端快照中不存在，待同步 |

## 🧭 面板使用

- **三行工具区**：① 项目选择 + 刷新 … 设置　② 搜索过滤 + 仅已同步 + 设置列显隐　③ 选择：全选 / 反选 / 检查同步状态 / 同步选中 / 统计 … 导出 CSV
- **表格**：悬停表头列边界可**拖拽调宽**（自动记忆）；点击表头排序；右键单元格复制；`Ctrl+C` 复制所选单元格
- **过滤**：输入 `方法/路径/接口类` 关键词；前缀 `^` 为排除
- **导出 CSV**：按当前过滤与勾选导出 UTF-8 CSV

## 🏗️ 技术栈与架构

- OpenIDEA 官方 Rust SDK（`openidea-plugin` crate，WIT `openidea:plugin@1.27.0`），编译为 `wasm32-wasip2` 组件；`serde` / `serde_json` / `sha2` / `percent-encoding`。
- 纯逻辑层（spring / myhope / sync / action）不依赖 host，native 下可全量单测；所有 host 调用集中在 `lib.rs`、`settings.rs`、`sync/service.rs`、`views/`。
- 协议层 1:1 移植：增量 `pushOplog`、`X-API-Token` + `X-MyHope-Instance-ID`、三层隔离（`access_instance_id` / `user_app_id` / `workspace_id`）。

```text
src/
  lib.rs                 // register_plugin!(Main)：命令分发 + activate 事件订阅 + 重扫
  action/endpoint_url.rs // Copy 动作纯逻辑（光标定位方法、端口解析、URL/curl/JSON 模板）
  settings.rs            // 设置访问层（host::setting + storage 持久化 + secrets、绑定回写）
  spring/
    scanner.rs           // 轻量 Java 源码扫描器（PSI 替代）
    parser.rs            // Controller 组装层（注解 / 路径 / 参数 / JSON 骨架模板 / 类型索引）
  myhope/
    client.rs            // MyHopeClient（host::fetch + net 授权）
    converter.rs         // toMyHopeRequest / toSnapshotItems / buildOps / 内容比对
  sync/
    model.rs             // MyHope 数据契约（serde snake_case、SHA-256 id）
    bridge.rs            // spring parser → sync model 桥接（勾选过滤 / controller_groups）
    service.rs           // SyncService 编排 + check_sync_statuses + 绑定 / 重绑
  views/
    mod.rs               // 视图装配与动作分发（同步 / 检查 / 导出 / 目标选择 / 搜索）
    panel.rs             // 工具窗口 html 渲染与右键复制文本
    search.rs / store.rs // 自绘搜索、按项目隔离的持久化
    assets.rs / i18n.rs  // 内嵌 html 资源、中英文文案
```

## 🔧 开发与验证

前置：`wasm32-wasip2` target 与 `openidea-plugin` 工具
（`cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin`）。

```bash
# 原生单测（纯逻辑 + MockHost 集成）
CARGO_BUILD_JOBS=10 cargo test --lib

# 构建 WASM 插件产物（dist/plugin.wasm）
openidea-plugin build .

# 上传前核验清单 / 打包（签名需要发布者密钥）
openidea-plugin check .
openidea-plugin pack . --key <your.key> --publisher luyanfeng
```

真实服务端端到端验证：`examples/integration_check.rs`（native TcpStream，`MYHOPE_TOKEN` 等环境变量），
覆盖 Phase A 只读（bind / tokenInfo / 工作空间 / 分支 / 水位 / 拉 main 快照 + 本地 buildOps 断言）
与 Phase B 端到端同步到独立新分支（首次创建集合 + 请求、回读校验、二次同步幂等）。

## 📚 文档

- 需求 / 设计 / 规格：`openspec/changes/myhope-sync-port/`（proposal / design / specs / tasks）
- 行为对照基准：旧 IntelliJ 插件 `myhope-sync-plugin`

## 📄 License

未指定（本项目当前未附带 LICENSE 文件）。如有需要请联系作者。
