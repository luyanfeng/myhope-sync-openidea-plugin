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
