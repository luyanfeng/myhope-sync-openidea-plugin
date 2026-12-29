# Spec Delta

## Purpose

把扫描出的 Spring 端点按增量 oplog 协议同步到 MyHope 分支快照：绑定校验、工作空间与分支匹配/创建、水位对齐、OCC 并发重试、同步状态实时比对、auto-PR，协议与旧 IntelliJ 插件完全一致。

## ADDED Requirements

### Requirement: MyHope 认证与实例绑定
插件 SHALL 使用 `X-API-Token` 与 `X-MyHope-Instance-ID` 两个 header 访问 `/pr-api/`；首次使用通过 token-info / bind-myhope 获取 `access_instance_id` 与 `user_app_id` 并写回设置。HTTP 200 视为绑定有效。

#### Scenario: 首次绑定
- **WHEN** 用户配置了 serverUrl 与 Token 且尚未绑定
- **THEN** 插件调用 token-info，失败则调用 bind-myhope，成功后回写绑定信息

#### Scenario: 绑定被顶掉
- **WHEN** 服务端校验绑定失败且本地曾有绑定（非网络故障）
- **THEN** 插件中止同步并提示用户通过「重新绑定」动作恢复，禁止自动抢回绑定

### Requirement: 工作空间与分支管理
插件 SHALL 按配置匹配/选择工作空间（先按保存 id、再 isDefault、再首个）与分支（按名匹配，不存在则创建，id 用确定性 `generateEntityId("br", name)`）。

#### Scenario: 分支不存在时自动创建
- **WHEN** 目标分支名在工作空间不存在
- **THEN** 插件创建该分支（visibility=personal）并保存 branchId

### Requirement: 增量同步写入
插件 SHALL 仅通过增量 `pushOplog` 写入分支（禁止全量推送/导入）；先 `getOplogHead` 取实时水位作 baseSeq，再 `getSnapshot` 取服务端 items 作 diff 基准，`buildOps` 生成 op（≤500/批），内容无差异时不推送。匹配语义：request 按 method+fullPath 在**同一 parent 集合**内匹配更新、否则创建；collection 按 title 在目标目录树内匹配；陈旧实体走 update，绝不新建/删除/移动。

#### Scenario: 无差异不推送
- **WHEN** 本地端点与服务端快照完全一致
- **THEN** 不产生任何 op，同步结果 success=0、failed=0

#### Scenario: 新增端点
- **WHEN** 本地出现服务端不存在的端点
- **THEN** 生成 create op（确定性 id `hr_` + method:fullPath 的 SHA-256 前 12 hex）

#### Scenario: 内容变化
- **WHEN** 端点参数/描述等变化而 method+url 未变
- **THEN** 生成对应字段的 update op 并使用服务端实体 id

### Requirement: OCC 并发重试
插件 SHALL 推送遇 409 且 reason=occ_conflict 时用 `server_max_seq` 更新水位重推，最多 3 次；`server_max_seq` 未推进时改查实时水位；非 occ_conflict 的拒绝立即中止。

#### Scenario: 冲突后重推成功
- **WHEN** pushOplog 返回 409 且 accepted=false、reason=occ_conflict、server_max_seq=新水位
- **THEN** 插件以新水位为 base_seq 重新生成该批 seq 重推，成功后推进水位

#### Scenario: 重试耗尽
- **WHEN** 重推 3 次仍冲突
- **THEN** 同步失败并提示用户稍后重试，不把行标记为已同步

### Requirement: 同步状态实时比对
插件 SHALL 以「服务端快照现状 vs 本地代码实时内容」唯一口径计算每行状态：未命中=UNSYNCED、命中且内容一致=SYNCED、命中但内容不同=MODIFIED；不做任何本地 hash 式状态推断。同步失败不得标 SYNCED。

#### Scenario: 检查同步状态
- **WHEN** 用户勾选端点并点击「检查同步状态」
- **THEN** 插件拉取服务端快照并按 method+fullPath 在目标目录树内比对，逐行回填状态

#### Scenario: 同步成功后标绿
- **WHEN** 增量推送整体成功
- **THEN** 被推送端点行标记为 SYNCED

### Requirement: 自动发布 PR
插件 SHALL 在配置开启自动发布且同步实际推送成功时，从当前分支向目标分支创建 PR；同 source→target 已有进行中 PR 时跳过；PR 创建失败不阻断同步结果但记录提示。

#### Scenario: 自动创建 PR
- **WHEN** 同步推送成功且 autoPublishPr 开启、目标分支已配置
- **THEN** 插件检查无进行中 PR 后创建 PR，并在结果中提示 prCreated

### Requirement: 同步结果与进度
插件 SHALL 返回包含 total/success/failed/collectionsCreated/requestsCreated/requestsUpdated/errors/prCreated 的结果对象；`isSuccess = failed==0 && errors.isEmpty()`；同步过程通过后台任务显示进度并可取消。

#### Scenario: 失败计数正确
- **WHEN** 同步因配置缺失/查询失败/重试耗尽早退
- **THEN** failed 计数为非零（下限 1），避免误判成功
