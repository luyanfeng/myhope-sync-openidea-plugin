# Progress Log

Use this file as the chronological record of work performed, files changed, validation results, and errors.

## Session: [DATE]

Replace `[DATE]` with the date of this work session.

### Phase 1: [Title]

- **Status:** in_progress
- **Started:** [timestamp]
- Actions taken:
  -
- Files created/modified:
  -

Use the same status values as `task_plan.md`: `pending`, `in_progress`, or `complete`. Add concrete actions and paths as the phase advances.

### Phase 2: [Title]

- **Status:** pending
- Actions taken:
  -
- Files created/modified:
  -

## Test Results

Keep a row for each requirement. Name the requirement and its check in the Test column. Record the expected and actual results. After a correction, keep unaffected rows and mark any missing or interrupted check open.

| Test | Input | Expected | Actual | Status |
|------|-------|----------|--------|--------|
|      |       |          |        |        |

## Error Log

Record errors promptly, including the attempt number and resolution. Change the approach before retrying a failed action.

| Timestamp | Error | Attempt | Resolution |
|-----------|-------|---------|------------|
|           |       | 1       |            |

## 5-Question Reboot Check

Use this table when resuming to confirm the current phase, destination, goal, findings, and completed work.

| Question | Answer |
|----------|--------|
| Where am I? | Phase X |
| Where am I going? | Remaining phases |
| What's the goal? | [goal statement] |
| What have I learned? | See findings.md |
| What have I done? | See above |

---

After a correction, phase change, error, check or handoff, append one checkpoint line at the end. Include current scope, superseded actions, outcome, tested inputs, latest result, evidence source and next action.

## 2026-12-30 关键修复：net:ask 未生效根因
scope: plugin.toml capabilities + settings_saved 文案
问题: 验证恒报 Denied(net:localhost)、应用误导显示"连接成功"
根因: SDK net_ask 拦截与 net:setting:serverUrl 派生 host 相同的请求（直接 denied 不弹窗 #3809）；
      自绘面板 serverUrl 落 storage，schema serverUrl 默认值 http://localhost:3462 恰好命中 localhost
修复: 移除 net:setting:serverUrl/net.http:setting:serverUrl，仅留 net:ask；应用文案改 settings_saved
验证: cargo test 156/0；build/check 通过；integration_check 真实 token 连通 127.0.0.1:3462 全通过
下一步: 用户重装 dist/myhope-sync.oiplugin，首次验证选 Always allow

## 2026-12-30 复检：net:ask 从设置面板永不弹窗（SDK 硬约束）
scope: plugin.toml capabilities
再报错后复核 SDK v0.1.63 源码，确认 net:ask 失效不是版本/重装问题而是设计：
- ViewEvent::Message -> user_invoked=false（runtime.rs view_event 3037 行）
- ask_net: client = user_invoked.then(..) -> None（wit_host.rs 692 行）
- 宿主 net_ask: client=None -> Ok(None) 不弹窗直接拒绝
- net:setting 需 schema 值+SDK 设置页批准；插件 API 仅只读 settings.get，写不了 schema
修法: 静态 grant net:localhost/net:127.0.0.1（loopback http 保留 net: 规则），
      面板/后台/搜索全路径直接放行；保留 net:ask（命令路径弹）+net:setting（SDK 页批准接任意 host）。
验证: cargo test 156/0；check/build 通过；0f5a138 已推送
下一步: 用户重装 dist/myhope-sync.oiplugin，localhost/127.0.0.1 即通；远程 host 需在 SDK 设置页批准

## 2026-12-30 同步选中对齐旧插件（确认框 + 目标集合选择弹窗）
scope: plugin.toml / web/target.html / views(mod,protocol,i18n)
问题: 同步选中弹两次 QuickPick 强选工作空间/分支、目标集合用保存值、无确认框/子目录复选框
修法: 工作空间/分支取自设置（不再选）；host::confirm 确认数量；新增 myhope-target-dialog
      (contributes.dialogs + web/target.html 静态页) boot 下发集合层级 + 回显 + 子目录复选框，
      确认后写回 target_collection_id/create_sub_directory 再同步（SyncSelected → 打开浮层 →
      SyncTargetChosen → run_sync_for）；取消清 pending。SDK 无 close API → 浮层确认后显示结果、
      由用户点外部关闭。
验证: cargo test 158/0；check 2×dialogs；build/pack 通过（web/target.html 入包）
提交: a48bac3

## 2026-12-30 全选/反选失效 + 检查对齐旧插件
scope: src/views/assets.rs / src/views/mod.rs
问题: 全选/反选改 checked map 未重绘 → 视觉不生效；检查只对勾选行比对并只更新勾选行状态
修法: 全选/反选改后 render() 重绘（作用域=当前可见行，同旧插件 selectAll/invertSelection）；
      check_scan_statuses 改只取勾选端点，空勾选/勾选过期 toast 返回不发请求，结果只
     insert 勾选行状态（未勾选保持原状，同旧插件 keyToStatus 仅覆盖勾选行）
验证: cargo test 159/0；check/build/pack 通过
提交: 62f0b07

## 2026-12-30 同步选中误推其它项目（选了 nethall 却同步了其它项目）
scope: src/views/mod.rs / src/views/panel.rs
问题: 项目下拉选 nethall 后点同步选中，其它项目也被同步。
根因: sync/check 直接用全量持久化勾选 snapshot.checked（跨项目累积、切项目不清理）
      过滤 scan.groups；旧插件 getSelectedEndpointsWithGroups 只取当前可见行勾选。
修法: 新增 panel::visible_checked_keys（按过滤+仅看已同步+项目下拉 snapshot.projects
      圈定可见行后与 checked 取交集），sync_checked_endpoints/check_scan_statuses 改用。
验证: 新增两模块回归测试（web+nethall，只选 nethall → 推送仅含 nethall）；cargo test 160/0；
      check/build/pack 通过
提交: 351e367
