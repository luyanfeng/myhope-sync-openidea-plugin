# Spec Delta

## Purpose

在 OpenIDEA 中以 html 视图承载 MyHope Sync 工具窗口（接口表格、目标选择、同步/刷新/检查动作、CSV 导出）与全局自绘接口搜索，UI 与旧 IntelliJ 插件视觉一致。

## ADDED Requirements

### Requirement: 工具窗口表格展示
插件 SHALL 在 OpenIDEA 工具窗口中用 html body 绘制接口表格，列与旧插件一致：序号、复选框、路径(含描述第二行)、Controller(含 @Api 标签第二行)、方法、参数、项目、同步状态底色（SYNCED 绿 / MODIFIED 蓝 / UNSYNCED 无底色）；序号列与复选框列为冻结列。

#### Scenario: 渲染扫描结果
- **WHEN** 用户点击「刷新」且扫描完成
- **THEN** 表格按 Controller→endpoint 顺序逐行渲染，路径/Controller 单元格含两行圆角标签，方法列显示 GET/POST 等

#### Scenario: 状态底色
- **WHEN** 同步状态计算完成
- **THEN** SYNCED 行浅绿/深绿、MODIFIED 行浅蓝/深蓝（随主题），UNSYNCED 无底色

### Requirement: 勾选与批量操作
插件 SHALL 支持逐行复选框（复选框列可编辑，仅该列可编辑）、全选可见行、反选可见行、统计当前选中/未选中/已同步/未同步数量（仅可见行）；「同步选中」「检查同步状态」作用于勾选行，按 Controller 重新聚合后提交。

#### Scenario: 全选与反选
- **WHEN** 用户点击「全选」再点「反选」
- **THEN** 全部可见行复选框翻转，统计标签同步更新

#### Scenario: 按勾选同步
- **WHEN** 用户勾选部分端点并点击「同步选中」
- **THEN** 仅勾选端点被同步，且按 controllerQualifiedName@moduleName 重新聚合成组

### Requirement: 过滤与排序
插件 SHALL 支持关键词过滤（目标列=路径/Controller/方法/参数/项目任一包含即命中；`^` 前缀为排除模式）、「仅已同步」过滤（只留 SYNCED）、列头点击排序；过滤结果自动重新勾选（可见行 √、隐藏行取消 √），排序与过滤影响统计与 CSV 导出。

#### Scenario: 排除模式
- **WHEN** 过滤框输入 `^/admin`
- **THEN** 路径/Controller 等任一列包含 `/admin` 的行被隐藏

#### Scenario: 仅已同步
- **WHEN** 勾选「仅已同步」
- **THEN** 仅显示 SYNCED 行

### Requirement: 列显隐与列宽持久化
插件 SHALL 支持通过列设置弹层切换路径/Controller/方法/参数/项目列的显隐，支持用户拖拽调整列宽，并把列显隐与列宽按项目持久化，重启后恢复。自动按内容自适应列宽，用户手动设置过的宽度不被覆盖。

#### Scenario: 隐藏列并恢复
- **WHEN** 用户隐藏「项目」列后重启 IDE
- **THEN** 项目列保持隐藏，其余列按持久化宽度显示

### Requirement: 导出 CSV
插件 SHALL 提供导出按钮，把当前排序/过滤后的可见行导出为 UTF-8（含 BOM）CSV，表头为 序号/路径/描述/接口类/Api标签/方法/参数/项目，字段按 CSV 规则转义。

#### Scenario: 导出中文数据
- **WHEN** 数据含中文与逗号并点击导出
- **THEN** 生成带 BOM 的 CSV，含逗号/引号/换行的字段用双引号转义

### Requirement: 复制选中单元格
插件 SHALL 支持在表格内选中单元格并按 Ctrl+C 复制其文本（两行标签单元格复制为「首行 第二行」）。

#### Scenario: 复制单元格
- **WHEN** 用户选中路径单元格并按 Ctrl+C
- **THEN** 该单元格文本写入系统剪贴板

### Requirement: 全局自绘搜索
插件 SHALL 提供 `Ctrl+\` 呼出的全局接口搜索：不预扫，输入触发 2 秒防抖后在后台解析/过滤，拆词（AND 语义，可关闭）、区分大小写、仅限当前模块、忽略词序（可关闭）、命中片段高亮、结果分页（每批 300 行 + 加载更多尾行）、搜索历史（Alt+A / Alt+Shift+A 回溯，上限 20 并持久化）、回车/双击跳转源码、标题栏可拖拽移动。

#### Scenario: 关键字搜索并跳转
- **WHEN** 用户输入 `user` 并回车选中某结果
- **THEN** 打开该端点 Controller 方法所在源码位置

#### Scenario: 拆词 AND 匹配
- **WHEN** 开启拆词后输入 `api/order`
- **THEN** 仅返回同时命中 `api` 与 `order` 的端点

#### Scenario: 历史回溯
- **WHEN** 用户按 Alt+A
- **THEN** 搜索框回填上一次搜索词并触发重新搜索

### Requirement: 刷新与状态动作
工具窗口「刷新」SHALL 完成后台扫描 + 服务端状态核对 + 表格刷新 + 耗时显示；同步目标通过目标选择（工作空间/分支/目标集合）对话框确定；操作以后台任务带进度执行且可取消。

#### Scenario: 刷新流程
- **WHEN** 用户点击「刷新」
- **THEN** 后台扫描 Controller、核对服务端状态、更新表格与统计、显示耗时，并将扫描结果缓存供重启恢复
