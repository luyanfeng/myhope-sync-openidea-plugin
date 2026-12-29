# Spec Delta

## Purpose

插件的配置体系：serverUrl/Token/语言/日志级别/工作空间/分支/同步目标/auto-PR 的全局与项目级分层合并覆盖、绑定信息回写、API Token 入系统钥匙串、以及按项目隔离的持久化（扫描缓存/列设置/搜索历史）。

## ADDED Requirements

### Requirement: 设置 schema 与设置页
插件 SHALL 通过 JSON schema 声明设置（serverUrl、语言 en/zh、日志级别、分支名、创建子目录开关、目标集合、autoPR 开关、PR 目标分支），并在 OpenIDEA 设置中生成页面，支持中英文文案。

#### Scenario: 设置页可见
- **WHEN** 用户在 OpenIDEA 设置中打开插件节点
- **THEN** 显示上述全部设置项，读取到的值为用户保存值或 schema 默认值

### Requirement: 全局与项目级覆盖
插件 SHALL 实现两层设置：账号级字段（serverUrl/Token/语言/日志级别/绑定信息）项目级非空才覆盖全局，空则回落全局默认；同步目标字段（工作空间/分支/目标集合/autoPR 等）始终按项目保存。

#### Scenario: 项目级覆盖回落
- **WHEN** 项目级 serverUrl 为空而全局有值
- **THEN** 业务读取使用全局 serverUrl

#### Scenario: 同步目标按项目隔离
- **WHEN** 两个项目各自配置不同分支
- **THEN** 各项目读取到各自的分支配置，互不干扰

### Requirement: API Token 存钥匙串
插件 SHALL 将 API Token 声明为 secret 存系统钥匙串，不在设置页明文展示；网络请求时用 `{{secret:...}}` 占位填充 header。

#### Scenario: 配置 Token
- **WHEN** 用户首次输入 API Token
- **THEN** 存入系统钥匙串，请求 header `X-API-Token` 使用该值

### Requirement: 绑定信息回写分层
插件 SHALL 在绑定/校验成功后把 `access_instance_id` / `user_app_id` 写回：项目级已显式覆盖 serverUrl 或 Token 时写项目级，否则写全局。

#### Scenario: 绑定写回
- **WHEN** 用户使用全局 serverUrl/Token 完成首次绑定
- **THEN** 绑定信息写入全局层，后续各项目可复用

### Requirement: 按项目隔离的持久化
插件 SHALL 将扫描缓存、选中的项目集合、列显隐/列宽、搜索历史等按项目隔离持久化（以项目根为 key 前缀存 storage 或写项目内文件），重启后恢复。

#### Scenario: 重启恢复缓存
- **WHEN** 用户上次刷新后关闭并重开 IDE
- **THEN** 工具窗口直接以缓存数据渲染并提示来源为缓存

#### Scenario: 跨项目不串数据
- **WHEN** 切换打开另一项目
- **THEN** 该项目读到自己项目的缓存/历史/列设置

### Requirement: 实例 ID 与用户标识生成
插件 SHALL 生成并持久化 `X-MyHope-Instance-ID`（`mh_` 前缀，每实例唯一）与 MyHope 用户标识（`idea_` 前缀 + 系统用户名作为显示名），生成后不重复。

#### Scenario: 首次使用生成实例 ID
- **WHEN** 设置中尚无 instanceId
- **THEN** 生成 `mh_` + 16 位随机 hex 并持久化，后续请求使用稳定值
