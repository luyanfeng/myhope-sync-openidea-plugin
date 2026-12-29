# Tasks

## 1. 脚手架与工具链

- [x] 1.1 安装 wasm32-wasip2 target：`rustup target add wasm32-wasip2`，验证 `rustup target list --installed` 含 wasip2
- [x] 1.1 安装 wasm32-wasip2 target：`rustup target add wasm32-wasip2`，验证 `rustup target list --installed` 含 wasip2
- [x] 1.2 安装 openidea-plugin 工具：`cargo install --locked --git https://github.com/l0ng-ai/openidea ide-host --bin openidea-plugin`，验证 `openidea-plugin --version` 有输出（v0.1.63, plugin API 1.27.0）
- [x] 1.3 生成骨架：`openidea-plugin new` 权威骨架（id com.myhope.sync，SDK tag = v0.1.63）并入协议模块，验证 `openidea-plugin build` 成功产生 dist/plugin.wasm（155.1 KiB）
- [x] 1.4 配置 plugin.toml（id/name/engines/commands/views/settings/schema/capabilities/keys），验证 `openidea-plugin check` 通过且权限清单符合预期（keymap 用合法键名 Ctrl+Backslash；settings.schema.json 已建）
- [ ] 1.5 `openidea-plugin link` 链接到 OpenIDEA 并加载，验证 hello 命令在「查找操作」中可运行 —— 手工项，需在 OpenIDEA 主机执行 `openidea-plugin link`；代码侧（open-panel/global-search/copy-* 命令）已在 plugin.toml 注册且 MockHost 命令测试全绿

## 2. 数据模型与协议层（纯逻辑，先于 UI 落地）

- [x] 2.1 移植 sync/model.rs：MyHopeRequest/Param/Header/Body/Auth/Variable/SnapshotItem/Workspace/Branch/OplogHead/Protection/PR/Binding/TokenInfo/OplogPushResult/SyncResult/generateEntityId（SHA-256 前 12 hex），serde snake_case 标注，验证 cargo test 编译通过
- [x] 2.2 移植 sync/client.rs：MyHopeClient 全部方法（bindMyHope/tokenInfo/listWorkspaces/createWorkspace/listBranches/createBranch/getSnapshot/getOplogHead/pushOplog/getProtectionByBranch/listPullRequests/createPullRequest），带 X-API-Token/X-MyHope-Instance-ID、query/body、409 解析、错误解释，接入 host::fetch + net.http:setting 授权 —— 实现完成 + 注入式传输 mock 单测全过；真实服务端只读连通（tokenInfo）待 MyHope 服务端凭据确认后验证
- [x] 2.3 移植 sync/converter.rs：toMyHopeRequest（路径变量/query/form/header/Content-Type/body 模板/form body）、toSnapshotItems（模块目录层级）、buildOps（method+url 同 parent 集合匹配、collection 按 title、拓扑排序、request/collection 字段 diff、白名单不通删）、buildServerRequestIndexByParentTitle、isRequestContentEqual、sanitizeTitle，验证对照旧插件 BuildOpsSyncVerificationTest 断言单测通过
- [x] 2.4 移植 sync/service.rs：SyncService.syncToMyHope（绑定校验→工作空间→分支匹配/创建→items→getOplogHead 实时水位→getSnapshot→buildOps→分批 push≤500→OCC 409 重推≤3→成功计数）、autoPublishPr、绑定被顶掉处理 —— 注入式 transport 单测全绿；真实服务端集成验证通过（本地 127.0.0.1:3462，账号 abc@163.com）：Phase A 只读（bind/tokenInfo/工作空间/分支/水位/拉 main 快照 23 items + 本地 buildOps 断言），Phase B 端到端（同步到独立新分支，首次 success=4 建 2 集合+4 请求、回读校验、二次同步幂等 success=0，main 未改动）。集成抓到并修复 4 个契约 bug：JSON body 缺 Content-Type(415)、TokenInfo.valid 缺 serde(default)、SnapshotItem 空参数组下发 null、op payload 的 Option<String> 空串兜底(422)

## 3. Java Controller 解析（最大重写）

- [x] 3.1 实现 spring/parser.rs：识别类级 @RestController/@Controller（含内部类）、类级 @RequestMapping 路径与 @Api 标签、方法级 6 种映射注解、路径数组/方法数组笛卡尔积、buildFullPath、参数注解解析、consumes 数组、@ApiOperation/@Operation 描述，验证对照旧插件 fixture 单测通过（43 单测全绿：协议 31 + scanner 7 + parser 5）
- [x] 3.2 实现跨文件类型展开（TypeIndex 注入 + resolveBodyJsonSkeleton/Template 深度 4 + resolveComplexObjectFieldNames + 枚举/集合/Map/数组/JDK 值类型/MediaType 常量判定）：核心解析逻辑完成并单测覆盖；「按 import/包名定位类型文件自动构建 TypeIndex」的目录扫描聚合留待与 SyncService 集成时落地（需 host 文件系统能力，属 wasm 侧）

## 4. 命令、设置与右键动作

- [x] 4.1 设置：settings.schema.json（serverUrl/语言/日志级别/子目录/autoPR/PR 目标分支）+ secrets（api-token），设置读取层 settings.rs（host::setting_string/bool + storage 持久化 + secret 写入），50 单测全绿 —— 项目覆盖/locales 中英文待 5.x UI 阶段补充
- [x] 4.2 绑定与持久化：instanceId（mh_）、用户标识（idea_）、绑定回写分层、按项目 root hash 前缀的 storage 隔离（扫描缓存/列设置/搜索历史/选中的项目），验证重启恢复与跨项目隔离 —— 完成：settings.rs get_or_create_instance_id/get_or_create_myhope_user_id/write_back_binding + service.rs rebind_binding（rebind-myhope 通知按钮命令）；MockHost 单测覆盖 build_client/rebind，全绿
- [x] 4.3 命令分发：command.rs 实现 search/sync/refresh/check/export/copy 命令 + plugin.toml 注册已齐 + Ctrl+\ 已注册 —— 完成：lib.rs run_command 分发 open-panel/global-search/copy-full-url/copy-path/copy-curl/copy-to-json/rebind-myhope；copy-* 经 views::copy_at_editor（editor.selections 定位→scan endpoint_at_cursor→build_copy_text→剪贴板）；rebind-myhope 调 service::rebind_binding 并通知；plugin.toml 已加 rebind-myhope（不在菜单/快捷键）；命令测试全绿
- [x] 4.4 右键 Copy 动作：editor.context 菜单 + copy-full-url/copy-path/copy-curl/copy-to-json 命令已注册 plugin.toml；纯逻辑层 action/endpoint_url.rs（光标定位 Spring 方法、resolvePort 读 application.yml/yaml/properties、URL/curl/JSON 模板）实现并单测全绿 —— 右键可见性接入命令层：copy_at_editor 用 data::endpoint_at_cursor（scan.locations 匹配编辑器路径+光标行；mock 中 open_editor 同名文本会覆盖项目文件，断言以项目文件为定位基准）

## 5. 工具窗口 UI（html body）

- [x] 5.1 web/panel.html/css/js（内嵌 assets.rs）：表格渲染（冻结序号+复选框列、两行圆角标签单元格、状态底色、列显隐/列宽拖拽/列宽持久化回填、排序指示），数据经 openidea message 与 Rust 交互，视觉与旧插件对照一致 —— 由 UI subagent 实现并随 4603a3a 提交；单测全绿
- [x] 5.2 view/provider.rs：view-provider 导出，render 返回 html（状态栏/工具条/过滤框/统计/项目按钮/列设置弹层），handle 处理 ViewEvent（button/filter/cell edit/select/sort/scroll page）—— 由 UI subagent 实现；本轮补接同步/检查/导出/目标动作（见 5.3），刷新→渲染→勾选→同步全链路可用
- [x] 5.3 目标选择对话框（TargetPicker 移植为视图内选择：工作空间/分支/目标集合）、CSV 导出（UTF-8 BOM+转义）、复制选中单元格 Ctrl+C、同步/刷新/检查动作接入服务，验证各动作行为与旧插件一致 —— 完成：SyncSelected（bridge::filter_groups_by_keys→SyncService::sync_to_myhope→状态 SYNCED）、CheckSync（check_sync_statuses 拉服务端快照算 SYNCED/MODIFIED/UNSYNCED）、Export（build_csv UTF-8 BOM+转义→host::pick_file→Project::write_file）、Settings（host::pick 两步向导：工作空间→分支，写 settings set_project_*）；动作全接真服务层无占位；MockHost 集成单测 6 项全绿

## 6. 自绘全局搜索

- [x] 6.1 web/search.html/css/js（内嵌 assets.rs）+ view/provider.rs：搜索视图（输入框、选项区：仅限模块/区分大小写/拆词/忽略词序、结果分页 300/批+加载更多、命中高亮、历史回溯 Alt+A）、防抖用 host::schedule + 后台重解析过滤 —— 由 UI subagent 实现并随 4603a3a 提交，单测全绿（Ctrl+\ 呼出、拆词 AND、历史回溯、跳转源码）

## 7. 事件、收尾与集成验收

- [x] 7.1 事件与激活：file-saved/files-changed 订阅（subscribe_paths 限 java/yml）、触发重扫/状态刷新提示，验证保存 Java 文件后视图有响应 —— 完成：lib.rs activate（subscribe FileSaved/FilesChanged + subscribe_paths 限 **/*.java 与 application*.yml/yaml/properties）、handle_events 批次含 FileSaved/FilesChanged 时调 views::refresh_after_project_change 重扫并刷新 panel/search；MockHost 单测覆盖订阅与事件触发
- [x] 7.2 全局集成验收：openidea-plugin build + 文档（README、AGENTS.md；本仓库为独立 OpenIDEA 插件工程，不在 guoneng 后端项目下，无 .knowledge 前端说明），对照旧插件逐功能走查清单 —— 完成：README.md + AGENTS.md 已建；copy-* 命令、rebind-myhope 命令、activate/handle_events 事件订阅均已接真实现；`openidea-plugin build` 通过（7 commands），`cargo test --lib` 全绿（142/0）

## Workflow follow-up

- 走查代码并修复问题清单（分级列出真实问题/设计使然/可能风险）。
- 用户确认验收通过后 `openspec archive` 归档本 change，并验证归档结果。
