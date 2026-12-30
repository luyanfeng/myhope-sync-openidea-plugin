# Task Plan: 复刻旧插件设置面板（自定义 web 视图）

## Goal

把插件设置做成自带 web 视图的「设置面板」，UI 与行为对齐旧 IntelliJ 插件 ProjectAppSettingsConfigurable。

## Next Step

在 assets.rs 写 SETTINGS_CSS/SETTINGS_JS/settings_document；protocol.rs 加设置消息；settings_store 迁配置到 storage。

## Current Phase

Phase 3: Implementation

## Phases

### Phase 1: Requirements & Discovery
- [x] 读旧插件 ProjectAppSettingsConfigurable 全字段/文案/交互
- [x] 确认 SDK 能力（不可写 schema 设置；可 web 视图 + storage；net:ask 解决 Denied）
- **Status:** complete

### Phase 2: Planning & Structure
- [x] 决定：新增 myhope-settings 视图，配置迁移到 host::storage
- [x] 确认字段：serverUrl/apiToken/instanceId/显示令牌/验证/工作空间/分支/新建/自动PR/PR分支/语言/日志/子目录
- **Status:** complete

### Phase 3: Implementation
- [x] settings 存储层（读写 serverUrl/apiToken/language/logLevel/autoPublishPr 等）
- [x] assets.rs SETTINGS_CSS/JS/document
- [x] protocol.rs SettingsForm 消息
- [x] views/settings 模块 + mod.rs 分发 + 命令
- [x] plugin.toml 注册视图与命令，工具条「设置」按钮改为打开该视图
- [x] 搜索弹窗改为 contributes.dialogs popup=true + web/search.html（删除旧 myhope-search 视图）
- **Status:** done

### Phase 4: Testing & Verification
- [x] cargo test --lib 全绿（156/0，含设置面板 state/save/verify 与搜索弹窗 boot/reveal）
- [x] openidea-plugin build/check 通过（1 dialog + 2 views + 10 commands）
- [x] pack 通过（276.8KiB，含 web/search.html 静态页）
- [x] 老 schema 设置页保留作兼容，新面板取值经分层读写层一致
- **Status:** done

### Phase 5: Delivery
- [x] commit + push（49f6407 main）+ 告知重装验证
- **Status:** done
