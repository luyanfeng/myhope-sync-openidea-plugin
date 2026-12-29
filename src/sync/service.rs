//! 同步编排服务（1:1 对应旧插件 `service/SyncService.kt`）。
//!
//! 协调从 Spring Controller 分组到 myhope 分支快照的同步流程：
//! 绑定校验 → 工作空间 → 分支（按名匹配/创建）→ items 转换 → getOplogHead 实时水位 →
//! getSnapshot（diff 基准）→ buildOps（method+url/title 匹配，同一 parent 集合内）→
//! 分批 push_oplog（≤500/批，OCC 409 用 server_max_seq 更新水位重推≤3）。
//! 唯一写入通道为增量 push_oplog；禁止全量推送/导入接口（分支为空时 buildOps 生成全量 create ops）。
//! 水位不本地缓存（每次同步实时查询，保证多实例一致）。
//!
//! 与 IDE/host 解耦：HTTP 走注入式 [MyHopeClient]（生产用 `host::fetch`，测试注入 mock）；
//! 设置/持久化走 `crate::settings`（native 测试装 `MockHost`）。通知类副作用为独立
//! 自由函数（wasm 下真正弹出），编排只负责返回结果与标志位。
//!
//! 调用契约（由命令层落实）：调用前确保
//! `settings::get_or_create_instance_id()` / `settings::get_or_create_myhope_user_id()`
//! 已生成，client 用 `settings::api_token_placeholder()` 作 token 并以用户标识 `with_identity`，
//! 满足 servis 绑定需求；`project_name` 为当前工程名（分支默认名、PR 标题回落）。

use serde_json::{json, Value};

use openidea_plugin::{NotificationAction, NotificationLevel, host};

use crate::myhope::client::{MyHopeClient, MyHopeError, log_info};
use crate::myhope::converter::MyHopeDataConverter;
use crate::settings;
use crate::sync::model::{
    compute_endpoint_key, generate_entity_id, method_str, ControllerGroup, ItemType, SyncResult,
    SyncStatus,
};
use std::collections::BTreeMap;

/// 同步进度回调：`(提示文本, 进度 0.0~1.0)`。native 测试默认 no-op；
/// 生产命令层可接 `host::begin_task`/`task_report` 展示进度。
pub type ProgressFn = Box<dyn FnMut(&str, f32)>;

/// 同步编排服务。
pub struct SyncService<'a> {
    client: &'a mut MyHopeClient,
    /// 当前工程名：分支默认名、auto-publish PR 标题的空回落。
    project_name: String,
    progress: ProgressFn,
    /// 本次同步是否因「绑定可能被其他实例顶掉」而中止（true 时调用方应提示重新绑定）。
    pub binding_lost: bool,
}

/// 每批最大 op 数（对应旧插件常量 500）。
pub const BATCH_MAX_OPS: usize = 500;
/// OCC 冲突重推上限（对应旧插件常量 3）。
pub const OCC_RETRY_LIMIT: u32 = 3;

impl<'a> SyncService<'a> {
    /// 构造编排服务。[project_name] 用于分支默认名与 auto-publish PR 标题。
    pub fn new(client: &'a mut MyHopeClient, project_name: &str) -> Self {
        Self {
            client,
            project_name: project_name.to_string(),
            progress: Box::new(|_, _| {}),
            binding_lost: false,
        }
    }

    /// 注入进度回调（测试断言进度文本 / 生产接任务进度）。
    pub fn with_progress(mut self, f: ProgressFn) -> Self {
        self.progress = f;
        self
    }

    fn report(&mut self, text: &str, fraction: f32) {
        (self.progress)(text, fraction);
    }

    /// 同步 Controller 分组到 myhope 分支。
    ///
    /// 流程：绑定校验 → 工作空间 → 分支(匹配/创建) → items 转换 → getOplogHead 实时水位 →
    /// getSnapshot → buildOps → push_oplog（diff 生成 op、分批推送、409 OCC 用 server_max_seq 重推）。
    ///
    /// 任一必要查询失败（getOplogHead / getSnapshot）直接报错中止，不静默、不兜底、不重试；
    /// 写入只走增量 push_oplog（禁止全量推送/导入接口）。
    pub fn sync_to_myhope(
        &mut self,
        groups: &[ControllerGroup],
        target_parent_collection_id: Option<&str>,
    ) -> SyncResult {
        let total_endpoints: usize = groups.iter().map(|g| g.endpoints.len()).sum();
        let mut errors: Vec<String> = Vec::new();
        let converter = MyHopeDataConverter;
        log_info(&format!("syncToMyHope 开始，端点数={total_endpoints}"));

        self.report("开始同步到 MyHope...", 0.0);

        // ========== 1. 绑定校验 ==========
        if !settings::has_api_token() {
            log_info("未配置 API Token，中止同步");
            errors.push("未配置 API Token，请在设置中填写".to_string());
            return SyncResult {
                total: total_endpoints,
                failed: total_endpoints,
                errors,
                ..Default::default()
            };
        }

        // 确保实例 id 已生成（有效配置读取时已保证：全局单例生成）
        settings::get_or_create_instance_id();

        let mut access_instance_id = settings::access_instance_id();
        let mut user_app_id = settings::user_app_id();

        // 无条件 tokenInfo 轻校验：即便本地有缓存也校验服务端绑定是否仍有效。
        // 服务端 myhope_bindings 按 pr_user_id upsert 覆盖，token-info 要求 (pr_user, mh_xxx) 精确匹配，
        // 被其他实例顶掉后本地缓存已失效 → 必须校验并自愈抢回，避免使用失效绑定导致同步失败。
        let mut bound_ok = false;
        let mut token_err_msg = String::new();
        match self.client.token_info() {
            Ok(info) => {
                // HTTP 200 即代表服务端已确认 (token, instance) 绑定有效；tokenInfo 成功且 acc/app 非空即可用。
                // （勿依赖本地 TokenInfo.valid——服务端不下发该字段，恒为 false。）
                let acc_ok = info
                    .access_instance_id
                    .as_deref()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false);
                let app_ok = info
                    .user_app_id
                    .as_deref()
                    .map(|s| !s.is_empty())
                    .unwrap_or(false);
                if acc_ok && app_ok {
                    // 成功且有效 → 用返回值覆盖本地（可能优于旧缓存），写回分层继续
                    access_instance_id = info.access_instance_id.unwrap_or_default();
                    user_app_id = info.user_app_id.unwrap_or_default();
                    settings::write_back_binding(Some(&access_instance_id), Some(&user_app_id));
                    log_info(&format!(
                        "tokenInfo 校验通过并回写绑定: acc={access_instance_id} app={user_app_id}"
                    ));
                    bound_ok = true;
                }
            }
            Err(e) => {
                token_err_msg = e.message;
            }
        }

        // 未获得有效绑定（tokenInfo 失败 / invalid / 未绑定）
        if !bound_ok {
            let was_bound = !settings::access_instance_id().is_empty()
                || !settings::user_app_id().is_empty();
            let is_network_fault = token_err_msg.contains("网络请求失败");

            if was_bound && !is_network_fault {
                // 曾绑定过且 tokenInfo 失败非网络故障 → 判定"绑定可能被其他实例顶掉"。
                // 禁止自动抢回绑定：同步立即中止，通知用户决定是否重新绑定。
                log_info("绑定可能已被其他实例顶掉，同步中止（等待用户通过通知按钮重新绑定）");
                let abort_msg = "MyHope 绑定可能已被其他实例顶掉，同步中止。请点击通知中的「重新绑定」按钮恢复绑定";
                errors.push(abort_msg.to_string());
                notify_binding_lost();
                self.binding_lost = true;
                return SyncResult {
                    total: total_endpoints,
                    failed: total_endpoints,
                    errors,
                    ..Default::default()
                };
            }

            // 从未绑定（首次绑定）/ tokenInfo 网络故障 → 保留自动 bindMyHope 流程：
            // 成功继续，失败明确报错返回，不静默
            let bind_result = self.client.bind_myhope();
            match bind_result {
                Ok(binding) => {
                    let acc_ok = binding
                        .access_instance_id
                        .as_deref()
                        .map(|s| !s.is_empty())
                        .unwrap_or(false);
                    let app_ok = binding
                        .user_app_id
                        .as_deref()
                        .map(|s| !s.is_empty())
                        .unwrap_or(false);
                    if binding.ok && acc_ok && app_ok {
                        access_instance_id = binding.access_instance_id.unwrap_or_default();
                        user_app_id = binding.user_app_id.unwrap_or_default();
                        settings::write_back_binding(Some(&access_instance_id), Some(&user_app_id));
                        log_info(&format!(
                            "bindMyHope 绑定成功: acc={access_instance_id} app={user_app_id}"
                        ));
                    } else {
                        // bind 成功但服务端未返回有效绑定 → 明确报错（对应旧插件失败分支的兜底文案）
                        errors.push("绑定 myhope 失败: 服务端未返回 access_instance_id/user_app_id".to_string());
                        return SyncResult {
                            total: total_endpoints,
                            failed: total_endpoints,
                            errors,
                            ..Default::default()
                        };
                    }
                }
                Err(e) => {
                    log_info(&format!("绑定 myhope 失败: {}", e.message));
                    errors.push(format!("绑定 myhope 失败: {}", e.message));
                    return SyncResult {
                        total: total_endpoints,
                        failed: total_endpoints,
                        errors,
                        ..Default::default()
                    };
                }
            }
        }

        // 用户标识自动生成（不再要求手填；同步开始保证已生成，供 bind 身份与 op author 使用）
        settings::get_or_create_myhope_user_id();

        self.report("校验通过，正在获取工作空间...", 0.1);

        // ========== 2. 工作空间 ==========
        let workspaces = match self
            .client
            .list_workspaces(&access_instance_id, &user_app_id)
        {
            Ok(list) => list,
            Err(e) => {
                log_info(&format!("获取工作空间失败: {}", e.message));
                errors.push(format!("获取工作空间失败: {}", e.message));
                return SyncResult {
                    total: total_endpoints,
                    failed: total_endpoints,
                    errors,
                    ..Default::default()
                };
            }
        };
        if workspaces.is_empty() {
            log_info("没有可用工作空间");
            errors.push("没有可用工作空间".to_string());
            return SyncResult {
                total: total_endpoints,
                failed: total_endpoints,
                errors,
                ..Default::default()
            };
        }
        let workspace = workspaces
            .iter()
            .find(|w| w.id == settings::project_workspace_id())
            .or_else(|| workspaces.iter().find(|w| w.is_default))
            .or_else(|| workspaces.first())
            .expect("workspaces 非空，必能取到");
        let workspace_id = workspace.id.clone();
        settings::set_project_workspace_id(&workspace_id);
        log_info(&format!(
            "工作空间列表 {} 个，选用 {} ({workspace_id})",
            workspaces.len(),
            workspace.name
        ));

        self.report(
            &format!("工作空间: {}，正在获取分支...", workspace.name),
            0.25,
        );

        // ========== 3. 分支（按名匹配 / 创建） ==========
        let branch_name = {
            let saved = settings::project_branch_name();
            if saved.is_empty() {
                self.project_name.clone()
            } else {
                saved
            }
        };
        let branches = match self
            .client
            .list_branches(&access_instance_id, &user_app_id, 1, 50)
        {
            Ok(list) => list,
            Err(e) => {
                log_info(&format!("获取分支失败: {}", e.message));
                errors.push(format!("获取分支失败: {}", e.message));
                return SyncResult {
                    total: total_endpoints,
                    failed: total_endpoints,
                    errors,
                    ..Default::default()
                };
            }
        };
        let mut branch_id = branches
            .iter()
            .find(|b| b.name == branch_name)
            .map(|b| b.id.clone());
        if branch_id.is_none() {
            let created = self.client.create_branch(
                &access_instance_id,
                &user_app_id,
                &workspace_id,
                &generate_entity_id("br", &branch_name),
                &branch_name,
                "personal",
                None,
            );
            match created {
                Ok(info) => {
                    if info.id.is_empty() {
                        log_info("创建分支失败: 服务端未返回分支 id");
                        errors.push("创建分支失败: 服务端未返回分支 id".to_string());
                        return SyncResult {
                            total: total_endpoints,
                            failed: total_endpoints,
                            errors,
                            ..Default::default()
                        };
                    }
                    log_info(&format!("创建分支成功: {branch_name} → {}", info.id));
                    branch_id = Some(info.id);
                }
                Err(e) => {
                    log_info(&format!("创建分支失败: {}", e.message));
                    errors.push(format!("创建分支失败: {}", e.message));
                    return SyncResult {
                        total: total_endpoints,
                        failed: total_endpoints,
                        errors,
                        ..Default::default()
                    };
                }
            }
        }
        let branch_id = branch_id.expect("分支匹配或创建后必有 id");
        settings::set_project_branch_id(&branch_id);
        settings::set_project_branch_name(&branch_name);
        log_info(&format!(
            "分支列表 {} 个，匹配/创建 {branch_name} → {branch_id}",
            branches.len()
        ));

        self.report(&format!("分支: {branch_name}，正在转换 items..."), 0.5);

        // ========== 4. items 转换 ==========
        let items = converter.to_snapshot_items(
            groups,
            settings::create_sub_directory(),
            target_parent_collection_id,
        );
        if items.is_empty() {
            log_info("没有可同步的端点");
            errors.push("没有可同步的端点".to_string());
            return SyncResult {
                total: total_endpoints,
                failed: total_endpoints,
                errors,
                ..Default::default()
            };
        }
        let collection_count = items
            .iter()
            .filter(|i| i.r#type == ItemType::COLLECTION)
            .count();
        let request_count = items.iter().filter(|i| i.r#type == ItemType::REQUEST).count();
        log_info(&format!(
            "items 转换完成: {} 个（集合 {collection_count} / 请求 {request_count}）",
            items.len()
        ));

        self.report("正在同步（增量/初始化）...", 0.6);

        // ========== 5. 实时水位（不缓存） & 增量同步 ==========
        // 每次同步先 getOplogHead 拿服务端真实 currentSeq 作 baseSeq；失败直接报错中断（不静默、不兜底、不重试）
        let base_seq = match self
            .client
            .get_oplog_head(&access_instance_id, &user_app_id, &branch_id, &workspace_id)
        {
            Ok(head) => head.current_seq,
            Err(e) => {
                let err_msg = format!("获取服务端水位失败: {}", e.message);
                log_info(&err_msg);
                errors.push(err_msg);
                self.report("同步失败", 1.0);
                return SyncResult {
                    total: total_endpoints,
                    success: 0,
                    failed: total_endpoints,
                    errors,
                    ..Default::default()
                };
            }
        };
        log_info(&format!("getOplogHead 实时水位: current_seq={base_seq}"));

        // ========== 6. 增量路径（唯一推送通道） ==========
        // 禁全量推送：不调用 putSnapshot/导入类接口。分支为空（base_seq=0）时 buildOps 自然
        // 把全部本地 items 生成为 create ops，经 pushOplog 增量落库（等价"增量初始化"）。
        // a. 拉服务端当前 items（diff 基准）。失败即中止，避免基于错误基准生成错误 ops
        let server_items = match self.client.get_snapshot(
            &access_instance_id,
            &user_app_id,
            &workspace_id,
            &branch_id,
            None,
        ) {
            Ok(list) => list,
            Err(e) => {
                let err_msg = format!("获取服务端快照失败，已中止增量同步: {}", e.message);
                log_info(&err_msg);
                errors.push(err_msg);
                self.report("同步失败", 1.0);
                return SyncResult {
                    total: total_endpoints,
                    success: 0,
                    failed: total_endpoints,
                    errors,
                    ..Default::default()
                };
            }
        };

        // b. 生成本地 ops（method+url/title 匹配，限定目标目录范围，不做 id 比较）
        let author_id = {
            let uid = settings::get_or_create_myhope_user_id();
            if uid.is_empty() { "unknown".to_string() } else { uid }
        };
        let ops = converter.build_ops(
            &items,
            &server_items,
            base_seq,
            &branch_id,
            &workspace_id,
            &author_id,
            target_parent_collection_id,
        );
        if ops.is_empty() {
            log_info("目标目录内本地与服务端一致，无 ops 可推");
            self.report("同步完成（无变化）", 1.0);
            // 无差异：实际未推送任何 op，success 记 0（避免误导为"成功推送 N 个"），无失败
            return SyncResult {
                total: total_endpoints,
                success: 0,
                failed: 0,
                errors,
                ..Default::default()
            };
        }
        let created_collections = ops
            .iter()
            .filter(|op| op["op_type"].as_str() == Some("create_collection"))
            .count();
        log_info(&format!(
            "待推送 ops={}（其中 create_collection={created_collections}）",
            ops.len()
        ));

        // c. 分批 push（≤500/批），每批独立 OCC：409 → server_max_seq 更新水位重推，最多 3 次
        let batches: Vec<&[Value]> = ops.chunks(BATCH_MAX_OPS).collect();
        // 请求类 op 总数：用于失败时准确统计“未能推送的端点变更数”
        let total_request_ops = ops.iter().filter(|op| is_request_op(op)).count();
        let mut current_seq = base_seq;
        let mut pushed_ops = 0usize;
        let mut pushed_collections = 0usize;
        let mut pushed_request_ops = 0usize;
        let mut pushed_request_create_ops = 0usize;
        let mut pushed_request_update_ops = 0usize;
        let mut sync_success = true;

        'batch_loop: for batch in batches {
            let mut attempt = 0u32;
            let mut batch_ok = false;
            let mut batch_hard_failed = false;
            while attempt < OCC_RETRY_LIMIT {
                attempt += 1;
                // 本批按 base_seq 连续重编号
                let reseq: Vec<Value> = batch
                    .iter()
                    .enumerate()
                    .map(|(i, op)| {
                        let mut cloned = op.clone();
                        cloned["seq"] = json!(current_seq + 1 + i as u32);
                        cloned
                    })
                    .collect();
                let unit_key = format!("{branch_id}:{workspace_id}");
                let mut branch_ops = serde_json::Map::new();
                branch_ops.insert(
                    unit_key.clone(),
                    json!({ "base_seq": current_seq, "ops": reseq }),
                );
                let push_result = self.client.push_oplog(
                    &access_instance_id,
                    &user_app_id,
                    &workspace_id,
                    &branch_ops,
                    None,
                );
                let unit = match push_result {
                    Ok(map) => map.get(&unit_key).cloned(),
                    Err(e) => {
                        errors.push(format!("增量推送失败: {}", e.message));
                        batch_hard_failed = true;
                        break;
                    }
                };

                match unit {
                    Some(u) if u.accepted => {
                        current_seq = u.server_max_seq.unwrap_or(current_seq + batch.len() as u32);
                        pushed_ops += batch.len();
                        pushed_collections += batch
                            .iter()
                            .filter(|op| op["op_type"].as_str() == Some("create_collection"))
                            .count();
                        pushed_request_ops += batch.iter().filter(|op| is_request_op(op)).count();
                        pushed_request_create_ops += batch
                            .iter()
                            .filter(|op| op["op_type"].as_str() == Some("create_request"))
                            .count();
                        pushed_request_update_ops += batch
                            .iter()
                            .filter(|op| op["op_type"].as_str() == Some("update_request"))
                            .count();
                        batch_ok = true;
                        break;
                    }
                    Some(u) => {
                        // 服务端 branch oplog 的拒收原因只有 occ_conflict；出现其它 reason 说明是
                        // 不可重试的拒绝，原地重推只会浪费重试次数，直接中止。
                        if let Some(reason) = &u.reason {
                            if reason != "occ_conflict" {
                                errors.push(format!(
                                    "推送被服务端拒绝（reason={reason}），已中止。请到 MyHope 端检查该分支状态"
                                ));
                                batch_hard_failed = true;
                                break;
                            }
                        }
                        // server_max_seq 缺失或未推进（等于当前 base_seq）时，用同一 base_seq 重推必然再次冲突，
                        // 改为回查服务端实时水位，避免三次重试全部空转。
                        let reported = u.server_max_seq;
                        let next_base = match reported {
                            Some(v) if v != current_seq => v,
                            _ => {
                                let head = self.client.get_oplog_head(
                                    &access_instance_id,
                                    &user_app_id,
                                    &branch_id,
                                    &workspace_id,
                                );
                                match head {
                                    Ok(h) => h.current_seq,
                                    Err(e) => {
                                        errors.push(format!(
                                            "OCC 冲突后重新查询服务端水位失败: {}",
                                            e.message
                                        ));
                                        batch_hard_failed = true;
                                        break;
                                    }
                                }
                            }
                        };
                        log_info(&format!(
                            "OCC 冲突，server_max_seq={reported:?}，改以 base_seq={next_base} 重试第 {attempt} 次"
                        ));
                        current_seq = next_base;
                        // 循环继续重推本批（re-seq 基于 nextBase）
                    }
                    None => {
                        errors.push("推送响应解析失败".to_string());
                        batch_hard_failed = true;
                        break;
                    }
                }
            }

            if !batch_ok {
                if !batch_hard_failed {
                    errors.push(format!(
                        "同步冲突（OCC）：重试 3 次后仍无法写入分支 {branch_name}。\
                         通常是另一个 IDEA 实例/他人正在高频写同一分支，\
                         请关闭其它实例后重新点击「同步选中」；已成功的批次不会重复推送。"
                    ));
                }
                sync_success = false;
                break 'batch_loop;
            }
        }

        // d. 水位不本地持久化（oplogBaseSeq 已删除）：下次同步实时 getOplogHead 重新获取，
        //    已成功推送的 batch 不会重复（服务端已落库的 seq 由服务端水位保证）
        self.report(if sync_success { "同步完成" } else { "同步失败" }, 1.0);
        log_info(&format!(
            "syncToMyHope 增量完成: success={sync_success}, ops={pushed_ops}, errors={}",
            errors.len()
        ));

        // auto-publish：同步成功且有实际推送时，若开关开启且配置了目标分支 → 尝试创建 PR（失败不阻断同步）
        let mut pr_created = false;
        let mut pr_error: Option<String> = None;
        if sync_success
            && pushed_ops > 0
            && settings::auto_publish_pr()
            && !settings::pr_target_branch_id().is_empty()
        {
            match self.auto_publish_pr(&access_instance_id, &user_app_id, &workspace_id, &branch_id)
            {
                Ok(created) => pr_created = created,
                Err(e) => {
                    pr_error = Some(e.message);
                    log_info(&format!("auto-publish PR 失败: {}", pr_error.as_deref().unwrap_or("")));
                }
            }
        }

        return SyncResult {
            total: total_endpoints,
            success: pushed_request_ops,
            // 失败端点 = 本次生成了请求 op 但未能成功推送的部分。不能用
            // totalEndpoints - pushedRequestOps：未变化的端点根本不产生 op，会被误计为失败。
            // 下限取 1：失败可能只发生在 collection op 上（此时没有 request op 差额），
            // 而 SyncResult.isSuccess 以 failed == 0 判定，必须保证失败时它不为 0。
            failed: if sync_success {
                0
            } else {
                std::cmp::max(1, total_request_ops.saturating_sub(pushed_request_ops))
            },
            collections_created: pushed_collections,
            requests_created: pushed_request_create_ops,
            requests_updated: pushed_request_update_ops,
            errors,
            pr_created,
            pr_message: if pr_created { None } else { pr_error },
            ..Default::default()
        };
    }

    /// 解析并确保绑定有效（只读/写混用的前置校验）。
    ///
    /// tokenInfo 成功（HTTP 200）→ 用返回并回写 acc/app；失败/未绑定 → 自动 bindMyHope。
    /// 与 [sync_to_myhope] 的绑定段同口径（但 check 是只读动作，不区分「被顶掉」是否中断，
    /// 失败直接返回错误文案）。
    fn resolve_binding(&mut self) -> Result<(String, String), String> {
        resolve_client_binding(&mut self.client)
    }

    /// 检查各端点与服务端当前快照的同步状态（**只读，不推送**）。
    ///
    /// 绑定 → 工作空间 → 分支（不创建）→ 拉快照 → 对每个本地端点按
    /// 「直接父集合 title + method:endpoint」与服务端 index 匹配：
    /// - 无匹配 → [SyncStatus::UNSYNCED]（服务端还没有该端点）
    /// - 有匹配且内容一致 → [SyncStatus::SYNCED]
    /// - 有匹配但内容不同 → [SyncStatus::MODIFIED]（本地已修改尚未推送）
    ///
    /// 返回键为端点内存键（[compute_endpoint_key]，与面板行/同步 diff 同口径），
    /// UI 层以此填充状态列。分支不存在时返回 Err（同步创建前无法比对）。
    pub fn check_sync_statuses(
        &mut self,
        groups: &[ControllerGroup],
        target_parent_collection_id: Option<&str>,
    ) -> Result<BTreeMap<String, SyncStatus>, String> {
        let converter = MyHopeDataConverter;

        let (access_instance_id, user_app_id) = self.resolve_binding()?;

        let workspaces = self
            .client
            .list_workspaces(&access_instance_id, &user_app_id)
            .map_err(|e| format!("获取工作空间失败: {}", e.message))?;
        if workspaces.is_empty() {
            return Err("没有可用工作空间".to_string());
        }
        let workspace = workspaces
            .iter()
            .find(|w| w.id == settings::project_workspace_id())
            .or_else(|| workspaces.iter().find(|w| w.is_default))
            .or_else(|| workspaces.first())
            .expect("workspaces 非空，必能取到");
        let workspace_id = workspace.id.clone();

        let branch_name = {
            let saved = settings::project_branch_name();
            if saved.is_empty() {
                self.project_name.clone()
            } else {
                saved
            }
        };
        let branches = self
            .client
            .list_branches(&access_instance_id, &user_app_id, 1, 50)
            .map_err(|e| format!("获取分支失败: {}", e.message))?;
        let branch = branches
            .iter()
            .find(|b| b.name == branch_name)
            .ok_or_else(|| format!("分支 {branch_name} 尚未创建，请先执行同步（同步会自动创建该分支）"))?;

        let server_items = self
            .client
            .get_snapshot(&access_instance_id, &user_app_id, &workspace_id, &branch.id, None)
            .map_err(|e| format!("获取服务端快照失败: {}", e.message))?;

        let index =
            converter.build_server_request_index_by_parent_title(&server_items, target_parent_collection_id);
        let mut statuses: BTreeMap<String, SyncStatus> = BTreeMap::new();
        for group in groups {
            for endpoint in &group.endpoints {
                let key = compute_endpoint_key(endpoint, group);
                let parent_title = MyHopeDataConverter::sanitize_title(&collection_title_of(group));
                let local = converter.build_local_request_item(endpoint);
                let match_key = format!("{}:{}", method_str(endpoint.http_method), endpoint.full_path);
                let status = match index.get(&parent_title).and_then(|m| m.get(&match_key)) {
                    Some(server_item) if converter.is_request_content_equal(&local, server_item) => SyncStatus::SYNCED,
                    Some(_) => SyncStatus::MODIFIED,
                    None => SyncStatus::UNSYNCED,
                };
                statuses.insert(key, status);
            }
        }
        log_info(&format!("checkSync 完成: {} 端点，{} 状态项", count_endpoints(groups), statuses.len()));
        Ok(statuses)
    }

    /// auto-publish：当前分支（source）→ 配置的目标分支（target）创建 PR。
    /// 若同 source→target 已存在进行中 PR 则跳过（不重复建）。
    ///
    /// @return 是否本次实际创建了 PR（false 可能是跳过，失败经 Err 抛出）。
    fn auto_publish_pr(
        &mut self,
        access_instance_id: &str,
        user_app_id: &str,
        workspace_id: &str,
        source_branch_id: &str,
    ) -> Result<bool, MyHopeError> {
        let target_branch_id = settings::pr_target_branch_id();

        // 1. 检查同 source→target 是否已有进行中 PR（branch_id=source 的列表，过滤 status 非 merged/closed）
        let list = self.client.list_pull_requests(
            access_instance_id,
            user_app_id,
            workspace_id,
            source_branch_id,
            None,
        )?;
        let in_progress = list.items.iter().any(|pr| {
            pr.target_branch_id.as_deref() == Some(target_branch_id.as_str())
                && pr.is_in_progress()
        });
        if in_progress {
            log_info(&format!(
                "auto-publish: 同 source→target 已有进行中 PR，跳过创建 (target={target_branch_id})"
            ));
            return Ok(false);
        }

        // 2. 创建 PR
        let target_branch_name = list
            .items
            .iter()
            .find(|pr| pr.target_branch_id.as_deref() == Some(target_branch_id.as_str()))
            .and_then(|pr| pr.target_branch_name.clone())
            .unwrap_or_else(|| target_branch_id.clone());
        let branch_name = {
            let saved = settings::project_branch_name();
            if saved.is_empty() {
                self.project_name.clone()
            } else {
                saved
            }
        };
        let title = format!("API 同步: {branch_name} → {target_branch_name}");
        let description = format!("由 MyHope Sync 插件自动发布（{}）", utc_now_string());
        let pr = self.client.create_pull_request(
            access_instance_id,
            user_app_id,
            workspace_id,
            source_branch_id,
            &target_branch_id,
            &title,
            Some(&description),
            None,
        )?;
        log_info(&format!(
            "auto-publish: PR 创建成功 id={} title={}",
            pr.id, pr.title.as_deref().unwrap_or("")
        ));
        notify_pr_created(&pr.id);
        Ok(true)
    }
}

/// 是否为请求 op（entity_id 前缀 hr_）。
fn is_request_op(op: &Value) -> bool {
    op.get("entity_id")
        .and_then(|v| v.as_str())
        .map(|s| s.starts_with("hr_"))
        .unwrap_or(false)
}

/// 本地 Controller 分组的集合标题（与 [MyHopeDataConverter::to_snapshot_items] 的
/// collection raw 同口径：api_tag → class-level path → 类名）。
fn collection_title_of(group: &ControllerGroup) -> String {
    if let Some(tag) = group.api_tag.as_deref().filter(|t| !t.trim().is_empty()) {
        tag.to_string()
    } else if let Some(path) = group.class_level_path.as_deref().filter(|p| !p.trim().is_empty()) {
        path.to_string()
    } else {
        group.controller_class_name.clone()
    }
}

/// 分组内端点总数。
fn count_endpoints(groups: &[ControllerGroup]) -> usize {
    groups.iter().map(|g| g.endpoints.len()).sum()
}

// ====================================================================
//  生产环境客户端构造 / 重新绑定（供命令层与 UI 动作接入）
// ====================================================================

/// 构造生产 MyHopeClient（校验 serverUrl/API Token，取全局实例 id 与用户标识）。
///
/// `X-API-Token` 头值用 `{{secret:api-token}}` 占位符，由 host::fetch 按 secrets 能力填充；
/// 实例 id / 用户标识由 [settings] 全局幂等生成并持久化。未配置时返回可展示的错误文案。
pub fn build_client() -> Result<MyHopeClient, String> {
    let url = settings::effective_ready_state()?;
    let instance_id = settings::get_or_create_instance_id();
    let user_id = settings::get_or_create_myhope_user_id();
    let user_name = settings::myhope_user_name();
    Ok(MyHopeClient::new(&url, settings::api_token_placeholder(), &instance_id)
        .with_identity(&user_id, &user_name))
}

/// 解析并确保绑定有效：tokenInfo 成功（HTTP 200）→ 用返回并回写 acc/app；失败/未绑定 →
/// 自动 bindMyHope 并回写。返回 `(access_instance_id, user_app_id)`。
///
/// 绑定解析在错误文案上不区分「被顶掉」与「未绑定」——那属于 [SyncService::sync_to_myhope]
/// 这类需要中断保护的写路径；只读/交互式路径（check sync、目标选择）直接报错更清晰。
/// 与 [SyncService::sync_to_myhope] 的绑定段同口径（tokenInfo 成功即信服务端，不依赖本地
/// `TokenInfo.valid`——服务端不下发该字段）。
pub fn resolve_client_binding(client: &mut MyHopeClient) -> Result<(String, String), String> {
    if !settings::has_api_token() {
        return Err("未配置 API Token，请在设置中填写".to_string());
    }
    settings::get_or_create_instance_id();

    let mut access_instance_id = settings::access_instance_id();
    let mut user_app_id = settings::user_app_id();

    let mut bound_ok = false;
    if let Ok(info) = client.token_info() {
        let acc_ok = info
            .access_instance_id
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        let app_ok = info
            .user_app_id
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if acc_ok && app_ok {
            access_instance_id = info.access_instance_id.unwrap_or_default();
            user_app_id = info.user_app_id.unwrap_or_default();
            settings::write_back_binding(Some(&access_instance_id), Some(&user_app_id));
            bound_ok = true;
        }
    }
    if !bound_ok {
        settings::get_or_create_myhope_user_id();
        let binding = client
            .bind_myhope()
            .map_err(|e| format!("绑定 myhope 失败: {}", e.message))?;
        let acc_ok = binding
            .access_instance_id
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        let app_ok = binding
            .user_app_id
            .as_deref()
            .map(|s| !s.is_empty())
            .unwrap_or(false);
        if !binding.ok || !acc_ok || !app_ok {
            return Err(
                "绑定 myhope 失败: 服务端未返回 access_instance_id/user_app_id".to_string()
            );
        }
        access_instance_id = binding.access_instance_id.unwrap_or_default();
        user_app_id = binding.user_app_id.unwrap_or_default();
        settings::write_back_binding(Some(&access_instance_id), Some(&user_app_id));
    }
    Ok((access_instance_id, user_app_id))
}

/// 用户点击通知「重新绑定」按钮后执行：重建 client → bindMyHope → 写回绑定。
/// 返回成功文案或可展示的错误信息。
pub fn rebind_binding() -> Result<String, String> {
    let mut client = build_client()?;
    let binding = client.bind_myhope().map_err(|e| format!("绑定失败: {}", e.message))?;
    let acc_ok = binding
        .access_instance_id
        .as_deref()
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    let app_ok = binding
        .user_app_id
        .as_deref()
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if !binding.ok || !acc_ok || !app_ok {
        return Err("重新绑定失败：服务端未返回 access_instance_id/user_app_id".to_string());
    }
    settings::get_or_create_myhope_user_id();
    let acc = binding.access_instance_id.unwrap_or_default();
    let app = binding.user_app_id.unwrap_or_default();
    settings::write_back_binding(Some(&acc), Some(&app));
    log_info(&format!("rebind 成功: acc={acc} app={app}"));
    Ok(format!("重新绑定成功：已恢复绑定 (acc={acc})"))
}

// ====================================================================
//  通知（wasm 生产弹真实通知；native 测试经 MockHost 记录）
// ====================================================================

/// 弹“绑定可能被顶掉”错误通知，附「重新绑定」按钮（点击执行 `rebind-myhope` 命令，
/// 即 [rebind_binding]，不自动抢回）。
pub fn notify_binding_lost() {
    let _ = host::notify_with_actions(
        NotificationLevel::Error,
        "MyHope Sync",
        "MyHope 绑定可能已被其他实例顶掉，同步中止。点击「重新绑定」恢复绑定后再试。",
        &[NotificationAction::new("重新绑定", "rebind-myhope")],
    );
}

/// auto-publish 创建 PR 成功的信息通知。
pub fn notify_pr_created(pr_id: &str) {
    let _ = host::notify(
        NotificationLevel::Info,
        "MyHope Sync",
        &format!("PR 已创建：{pr_id}，可在 MyHope 端查看。"),
    );
}

// ====================================================================
//  UTC 时间戳（PR 描述用；无 chrono 依赖，Hinnant civil-from-days 算法）
// ====================================================================

/// 将 UNIX epoch 秒格式化为 `YYYY-MM-DDTHH:MM:SS`（UTC）。
fn format_utc(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    let hour = tod / 3600;
    let minute = (tod % 3600) / 60;
    let second = tod % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}")
}

/// 当前 UTC 时间戳字符串。
fn utc_now_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    format_utc(secs)
}

/// 天数（1970-01-01 起）→ 公历日期 (y, m, d)。Howard Hinnant 的 civil_from_days。
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    let year = if month <= 2 { year + 1 } else { year };
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::myhope::client::HttpTransport;
    use crate::sync::model::{EndpointParameter, HttpMethod, SpringEndpoint};
    use openidea_plugin::{HttpRequest, HttpResponse, mock::MockHost};
    use std::sync::{Arc, Mutex};

    // ======================== 测试辅助 ========================

    fn ok_json(status: u16, text: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: text.as_bytes().to_vec(),
        }
    }

    /// 带全文 mock（MockHost）与注入传输（scripted handler）的握手客户端。
    fn client_with(
        handler: impl Fn(&HttpRequest) -> std::result::Result<HttpResponse, String> + 'static,
    ) -> MyHopeClient {
        MyHopeClient::new(
            "https://myhope.example/",
            settings::api_token_placeholder(),
            "mh_test_instance",
        )
        .with_identity("idea_test_user", "Tester")
        .with_transport(Box::new(handler) as HttpTransport)
    }

    fn group(module: &str, qualified: &str, class_name: &str, endpoints: Vec<SpringEndpoint>) -> ControllerGroup {
        ControllerGroup {
            controller_class_name: class_name.into(),
            controller_qualified_name: qualified.into(),
            class_level_path: Some("/api".into()),
            module_name: module.into(),
            endpoints,
            api_tag: None,
        }
    }

    fn endpoint(method: HttpMethod, full_path: &str) -> SpringEndpoint {
        SpringEndpoint {
            controller_class_name: "UserController".into(),
            controller_class_qualified_name: "com.example.UserController".into(),
            method_name: "list".into(),
            http_method: method,
            path: full_path.into(),
            full_path: full_path.into(),
            description: None,
            parameters: vec![EndpointParameter::new(
                "page".into(),
                "Integer".into(),
                crate::sync::model::ParamSource::QUERY,
                false,
            )],
            consumes: vec![],
        }
    }

    /// 覆盖一整个 happy-path 的响应路由（共享给多个测试）。
    /// 匹配用 `path.contains(suffix)`（URL 自带 query），head 必须排在 branches 之前。
    const HAPPY_ROUTES: &[(&str, &str)] = &[
        ("/auth/token-info", r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_1"}"#),
        ("/workspaces", r#"[{"id":"ws_1","name":"默认","is_default":true}]"#),
        ("/oplog/head", r#"{"branch_id":"br_1","workspace_id":"ws_1","current_seq":5,"head_commit_version":0,"head_tree_hash":null}"#),
        ("/branches", r#"{"items":[{"id":"br_1","name":"my-proj","is_primary":true}]}"#),
        ("/snapshot", r#"{"data":[]}"#),
    ];

    /// 装好含 token 的 mock 并装载秘钥；**返回值必须绑定**，否则 Drop 立即清空 mock。
    fn setup_token() -> MockHost {
        let host = MockHost::install();
        host.set_secret("api-token", "tok-secret-1");
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host
    }

    // ======================== 用例 ========================

    #[test]
    fn build_client_fails_without_configuration() {
        let _host = MockHost::install(); // 无 serverUrl / 无 secret
        let err = build_client().err().expect("should fail");
        assert!(err.contains("MyHope Server"), "err: {err}");
    }

    #[test]
    fn build_client_succeeds_with_server_and_token() {
        let host = MockHost::install().with_capabilities(&["net:*", "secrets", "storage"]);
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_secret("api-token", "tok");
        let client = build_client().expect("build_client");
        // 默认传输为 host::fetch（MockHost 以 net:* + on_fetch 应答）；实例 id / 用户 id 已全局生成
        assert!(client.bound_instance_id().starts_with("mh_"));
        assert!(!settings::get_or_create_instance_id().is_empty());
        assert!(!settings::get_or_create_myhope_user_id().is_empty());
        let _ = client;
    }

    #[test]
    fn rebind_binding_binds_and_persists() {
        let host = MockHost::install().with_capabilities(&["net:*", "secrets", "storage"]);
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_secret("api-token", "tok");
        host.on_fetch(|req| {
            assert!(req.url.contains("/bind-myhope"));
            assert_eq!(req.method, "PUT");
            Ok(HttpResponse {
                status: 200,
                headers: vec![],
                body: br#"{"ok":true,"access_instance_id":"acc_rebind","user_app_id":"app_rebind"}"#.to_vec(),
            })
        });
        let message = rebind_binding().expect("rebind");
        assert!(message.contains("acc_rebind"), "message: {message}");
        assert_eq!(settings::access_instance_id(), "acc_rebind");
        assert_eq!(settings::user_app_id(), "app_rebind");
    }

    #[test]
    fn rebind_binding_reports_bind_failure() {
        let host = MockHost::install().with_capabilities(&["net:*", "secrets", "storage"]);
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_secret("api-token", "tok");
        host.on_fetch(|_| {
            Ok(HttpResponse {
                status: 401,
                headers: vec![],
                body: br#"{"error":"unauthorized","description":"not bound"}"#.to_vec(),
            })
        });
        let err = rebind_binding().err().expect("should fail");
        assert!(err.contains("绑定失败"), "err: {err}");
    }

    #[test]
    fn check_sync_classifies_synced_modified_unsynced() {
        let _host = setup_token().with_capabilities(&["net:*", "secrets", "storage"]);

        // 服务端快照：集合 title "api" + 三个 request
        //  - /api/a：params 为空 vs 本地带 page 参数 → MODIFIED
        //  - /api/b：内容与本地完全一致 → SYNCED
        //  - /api/c：服务端不存在 → UNSYNCED
        let converter = MyHopeDataConverter;
        let ep_b = SpringEndpoint {
            controller_class_name: "UserController".into(),
            controller_class_qualified_name: "com.example.UserController".into(),
            method_name: "listB".into(),
            http_method: HttpMethod::GET,
            path: "/api/b".into(),
            full_path: "/api/b".into(),
            description: Some("desc b".into()),
            parameters: vec![],
            consumes: vec![],
        };
        let local_b = converter.build_local_request_item(&ep_b);
        let mut local_b_json = serde_json::to_value(&local_b).unwrap();
        // 序列化时 parent_id=None 被 skip，须补上真实父集合 id 才能进入 index
        local_b_json["parent_id"] = json!("hc_c");
        let data = json!([
            {"id":"hc_c","parent_id":null,"next_entity_id":null,"type":"collection","title":"_api","params":null,"headers":null,"request_variables":null,"auth":null,"body":null,"method":null,"endpoint":null,"pre_request_script":null,"test_script":null,"description":null},
            {"id":"hr_a","parent_id":"hc_c","next_entity_id":null,"type":"request","title":"/api/a","method":"GET","endpoint":"/api/a","params":[],"headers":[],"request_variables":[],"auth":{"authActive":true,"authType":"inherit"},"body":{"body":null,"contentType":null},"pre_request_script":"","test_script":"","description":null},
            local_b_json
        ]);

        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if path.contains("/snapshot") {
                // snapshot URL 含 /branches 子串，必须排在 branches 分支之前判断
                return Ok(ok_json(200, &serde_json::to_string(&json!({"data": data})).unwrap()));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        // 3 端点：/api/a(带 page 参数)、/api/b(无参+desc)、/api/c(无参)
        let g = group(
            "web",
            "com.example.UserController",
            "UserController",
            vec![
                endpoint(HttpMethod::GET, "/api/a"),
                SpringEndpoint {
                    http_method: HttpMethod::GET,
                    path: "/api/c".into(),
                    full_path: "/api/c".into(),
                    ..ep_b.clone()
                },
            ],
        );
        // 上一条带 page 参数；/api/b 单独追加
        let g_full = g;
        let mut g2 = g_full.clone();
        g2.endpoints = vec![ep_b];
        let groups = vec![g_full, g2];

        let mut service = SyncService::new(&mut client, "my-proj");
        let statuses = service.check_sync_statuses(&groups, None).expect("check");
        let get = |path: &str| {
            statuses
                .iter()
                .find(|(k, _)| k.contains(path))
                .map(|(_, s)| *s)
                .unwrap_or_else(|| panic!("缺少 {path} 状态"))
        };
        assert_eq!(get("/api/a"), SyncStatus::MODIFIED);
        assert_eq!(get("/api/b"), SyncStatus::SYNCED);
        assert_eq!(get("/api/c"), SyncStatus::UNSYNCED);
    }

    #[test]
    fn check_sync_missing_branch_errors() {
        let _host = setup_token().with_capabilities(&["net:*", "secrets", "storage"]);
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if path.contains("/auth/token-info") {
                return Ok(ok_json(200, r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_1"}"#));
            }
            if path.contains("/workspaces") {
                return Ok(ok_json(200, r#"[{"id":"ws_1","name":"默认","is_default":true}]"#));
            }
            if path.contains("/branches") {
                // 没有 my-proj 分支
                return Ok(ok_json(200, r#"{"items":[]}"#));
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });
        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/a")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let err = service.check_sync_statuses(&[g], None).err().expect("should fail");
        assert!(err.contains("尚未创建"), "err: {err}");
    }

    #[test]
    fn notify_binding_lost_carries_rebind_action() {
        let host = MockHost::install();
        notify_binding_lost();
        let notices = host.notifications();
        assert!(!notices.is_empty());
        assert!(
            notices.iter().any(|n| n.level == NotificationLevel::Error),
            "notices: {notices:?}"
        );
    }

    #[test]
    fn happy_path_root_sync_pushes_incremental_ops() {
        let _host = setup_token();

        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let branch_ops = body["branch_ops"].as_object().unwrap();
                assert_eq!(body["merge"], Value::Null);
                let key = branch_ops.keys().next().unwrap();
                let base_seq = branch_ops[key]["base_seq"].as_u64().unwrap();
                // 第一批也是唯一一批 base=5，seq 从 6 连续编号
                assert_eq!(base_seq, 5);
                let ops = branch_ops[key]["ops"].as_array().unwrap();
                assert_eq!(ops[0]["seq"].as_u64(), Some(6));
                assert_eq!(ops[0]["workspace_id"], "ws_1");
                assert_eq!(ops[0]["branch_id"], "br_1");
                let server_max = base_seq + ops.len() as u64;
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": server_max, "commit_version": 1}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        // 用一个端点（1 collection 模块+controller + 1 request = 3 ops）
        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);

        assert!(result.errors.is_empty(), "errors: {:?}", result.errors);
        assert!(result.is_success());
        assert_eq!(result.total, 1);
        assert_eq!(result.success, 1);
        assert_eq!(result.collections_created, 2);
        assert_eq!(result.requests_created, 1);
        assert_eq!(result.requests_updated, 0);
        assert_eq!(result.failed, 0);
        assert!(!service.binding_lost);
        // 绑定写回
        assert_eq!(settings::access_instance_id(), "acc_1");
        assert_eq!(settings::user_app_id(), "app_1");
        // 工作空间/分支落到项目级
        assert_eq!(settings::project_workspace_id(), "ws_1");
        assert_eq!(settings::project_branch_id(), "br_1");
        assert_eq!(settings::project_branch_name(), "my-proj");
    }

    #[test]
    fn creates_branch_when_missing() {
        let host = MockHost::install();
        host.set_secret("api-token", "tok");
        host.set_setting("serverUrl", "\"https://myhope.example\"");

        let created_branch: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let created_branch_2 = created_branch.clone();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": base_seq + 2}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            if path.contains("/auth/token-info") {
                return Ok(ok_json(200, r#"{"valid":false,"access_instance_id":"acc_1","user_app_id":"app_1"}"#));
            }
            if path.contains("/workspaces") {
                return Ok(ok_json(200, r#"[{"id":"ws_1","name":"默认","is_default":true}]"#));
            }
            if req.method == "POST" && path.contains("/pr-api/api/branches") && !path.contains('?') && !path.contains("oplog") {
                // create branch（无 query，body 携带 id/name/visibility）
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                assert_eq!(body["name"], "feat-x");
                assert_eq!(body["visibility"], "personal");
                assert_eq!(body["workspace_id"], "ws_1");
                *created_branch_2.lock().unwrap() = Some(body["id"].as_str().unwrap().to_string());
                return Ok(ok_json(200, r#"{"id":"br_new","name":"feat-x","visibility":"personal"}"#));
            }
            if req.method == "GET" && path.contains("/pr-api/api/branches?") {
                // list branches：空 → 触发创建
                return Ok(ok_json(200, r#"{"items":[]}"#));
            }
            if path.contains("/branches/oplog/head") {
                return Ok(ok_json(200, r#"{"branch_id":"br_new","workspace_id":"ws_1","current_seq":0,"head_commit_version":0,"head_tree_hash":null}"#));
            }
            if path.contains("/snapshot") {
                return Ok(ok_json(200, r#"{"data":[]}"#));
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        settings::set_project_branch_name("feat-x");
        let result = service.sync_to_myhope(&[g], None);
        assert!(result.is_success(), "{:?}", result.errors);
        assert!(created_branch.lock().unwrap().is_some());
        assert_eq!(settings::project_branch_id(), "br_new");
    }

    #[test]
    fn missing_token_aborts_before_any_call() {
        let _host = MockHost::install(); // 未存 secret
        let mut client = client_with(|_| Err("should not be called".into()));
        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "proj");
        let result = service.sync_to_myhope(&[g], None);
        assert_eq!(result.total, 1);
        assert_eq!(result.failed, 1);
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].contains("API Token"));
        assert!(!result.is_success());
    }

    #[test]
    fn binding_lost_aborts_and_flags() {
        let host = MockHost::install();
        host.set_secret("api-token", "tok");
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        // 曾绑定过 → 缓存有值
        settings::write_back_binding(Some("acc_lost"), Some("app_lost"));

        // tokenInfo 401（非网络故障）
        let mut client = client_with(|req| {
            assert!(req.url.contains("/auth/token-info"));
            Ok(ok_json(401, "unauthorized"))
        });
        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(service.binding_lost);
        assert_eq!(result.failed, 1);
        assert!(result.errors.iter().any(|e| e.contains("顶掉")));
        // 通知已记录
        assert!(host.notifications().iter().any(|n| n.level == NotificationLevel::Error));
    }

    #[test]
    fn first_bind_auto_binds_when_unbound() {
        let host = MockHost::install();
        host.set_secret("api-token", "tok");
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        // 未绑定过（无 acc/app 缓存）且 tokenInfo 401 → 自动 bindMyHope

        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": base_seq + 3}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            if path.contains("/auth/token-info") {
                return Ok(ok_json(401, "unauthorized"));
            }
            if req.method == "PUT" && path.contains("/bind-myhope") {
                return Ok(ok_json(200, r#"{"ok":true,"access_instance_id":"acc_new","user_app_id":"app_new"}"#));
            }
            if path.contains("/workspaces") {
                return Ok(ok_json(200, r#"[{"id":"ws_1","name":"默认","is_default":true}]"#));
            }
            if req.method == "POST" && path.contains("/pr-api/api/branches") && !path.contains('?') && !path.contains("oplog") {
                // 分支为空 → 创建
                return Ok(ok_json(200, r#"{"id":"br_1","name":"my-proj","visibility":"personal"}"#));
            }
            if req.method == "GET" && path.contains("/branches?") {
                return Ok(ok_json(200, r#"{"items":[]}"#));
            }
            if path.contains("/branches/oplog/head") {
                return Ok(ok_json(200, r#"{"branch_id":"br_1","workspace_id":"ws_1","current_seq":0,"head_commit_version":0,"head_tree_hash":null}"#));
            }
            if path.contains("/snapshot") {
                return Ok(ok_json(200, r#"{"data":[]}"#));
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(result.is_success(), "{:?}", result.errors);
        assert_eq!(settings::access_instance_id(), "acc_new");
        assert_eq!(settings::user_app_id(), "app_new");
        assert!(!service.binding_lost);
    }

    #[test]
    fn occ_conflict_retries_with_server_seq_then_succeeds() {
        let _host = setup_token();
        let pushes: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
        let pushes_2 = pushes.clone();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap() as u32;
                pushes_2.lock().unwrap().push(base_seq);
                // 前两次（base=5, 10）冲突 → 返回 server_max_seq 推进到 12、15；第三次接受
                let n = pushes_2.lock().unwrap().len();
                if n <= 2 {
                    let mut obj = serde_json::Map::new();
                    obj.insert(key.clone(), json!({"accepted": false, "server_max_seq": base_seq + 3, "reason": "occ_conflict"}));
                    return Ok(ok_json(409, &serde_json::to_string(&obj).unwrap()));
                }
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": base_seq + 3, "commit_version": 2}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(result.is_success(), "{:?}", result.errors);
        assert_eq!(result.success, 1);
        // 三次 push：base 5 → 8 → 11 → accepted
        let seqs = pushes.lock().unwrap().clone();
        assert_eq!(seqs, vec![5, 8, 11]);
    }

    #[test]
    fn occ_retries_exhausted_fails() {
        let _host = setup_token();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                // 恒冲突且 server_max_seq = base_seq（不推进）→ 触发回查水位
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": false, "server_max_seq": base_seq, "reason": "occ_conflict"}));
                return Ok(ok_json(409, &serde_json::to_string(&obj).unwrap()));
            }
            if path.contains("/branches/oplog/head") {
                // 回查水位恒为 5，不推进
                return Ok(ok_json(200, r#"{"branch_id":"br_1","workspace_id":"ws_1","current_seq":5,"head_commit_version":0,"head_tree_hash":null}"#));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(!result.is_success());
        // 失败端点下限 ≥1
        assert!(result.failed >= 1);
        assert!(result.errors.iter().any(|e| e.contains("同步冲突（OCC）")));
        assert_eq!(result.success, 0);
    }

    #[test]
    fn no_diff_returns_zero_without_push() {
        let _host = setup_token();
        let converter = MyHopeDataConverter;
        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        // 本地既有内容 → 作为服务端快照返回（build_ops 按 title/method+url 匹配，无 diff）
        let local = converter.to_snapshot_items(&[g.clone()], true, None);
        let snapshot_json = serde_json::to_string(&local).unwrap();

        let pushed: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
        let pushed_2 = pushed.clone();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                *pushed_2.lock().unwrap() += 1;
                return Ok(ok_json(200, "{}"));
            }
            if path.contains("/snapshot") {
                return Ok(ok_json(200, &format!(r#"{{"data":{snapshot_json}}}"#)));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(result.is_success(), "{:?}", result.errors);
        assert_eq!(result.success, 0);
        assert_eq!(result.failed, 0);
        assert_eq!(result.collections_created, 0);
        assert_eq!(*pushed.lock().unwrap(), 0);
    }

    #[test]
    fn auto_publish_creates_pr_when_enabled() {
        let host = MockHost::install();
        host.set_secret("api-token", "tok");
        host.set_setting("serverUrl", "\"https://myhope.example\"");
        host.set_setting("autoPublishPr", "true");
        host.set_setting("prTargetBranchId", "\"br_target\"");

        let created_pr: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let created_pr_2 = created_pr.clone();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": base_seq + 3}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            if path.contains("/pull-requests") && req.method == "GET" {
                return Ok(ok_json(200, r#"{"items":[],"total":0,"page":1,"per_page":20,"total_pages":1}"#));
            }
            if path.contains("/pull-requests") && req.method == "POST" {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                assert_eq!(body["target_branch_id"], "br_target");
                assert_eq!(body["source_branch_id"], "br_1");
                *created_pr_2.lock().unwrap() = Some(body["title"].as_str().unwrap().to_string());
                return Ok(ok_json(200, r#"{"id":"pr_1","status":"draft","title":"API 同步: my-proj → main"}"#));
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(result.is_success(), "{:?}", result.errors);
        assert!(result.pr_created);
        assert!(result.pr_message.is_none());
        let title = created_pr.lock().unwrap().clone().unwrap();
        assert!(title.contains("API 同步: my-proj"));
        // PR 成功通知已发出
        assert!(host.notifications().iter().any(|n| n.level == NotificationLevel::Info));
    }

    #[test]
    fn auto_publish_skips_existing_in_progress_pr() {
        let host = setup_token();
        host.set_setting("autoPublishPr", "true");
        host.set_setting("prTargetBranchId", "\"br_target\"");

        let create_calls: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
        let create_calls_2 = create_calls.clone();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": base_seq + 3}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            if path.contains("/pull-requests") && req.method == "GET" {
                // 已有进行中 PR（target=br_target）
                return Ok(ok_json(200, r#"{"items":[{"id":"pr_old","status":"draft","branch_id":"br_1","target_branch_id":"br_target","target_branch_name":"main"}],"total":1,"page":1,"per_page":20,"total_pages":1}"#));
            }
            if path.contains("/pull-requests") && req.method == "POST" {
                *create_calls_2.lock().unwrap() += 1;
                return Ok(ok_json(200, "{}"));
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });

        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let mut service = SyncService::new(&mut client, "my-proj");
        let result = service.sync_to_myhope(&[g], None);
        assert!(result.is_success());
        assert!(!result.pr_created);
        assert_eq!(*create_calls.lock().unwrap(), 0);
    }

    #[test]
    fn progress_reports_milestones() {
        let _host = setup_token();
        let progress: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let progress_2 = progress.clone();
        let mut client = client_with(move |req: &HttpRequest| {
            let path = req.url.as_str();
            if req.method == "POST" && path.contains("/branches/oplog") {
                let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
                let key = body["branch_ops"].as_object().unwrap().keys().next().unwrap().clone();
                let base_seq = body["branch_ops"][&key]["base_seq"].as_u64().unwrap();
                let mut obj = serde_json::Map::new();
                obj.insert(key.clone(), json!({"accepted": true, "server_max_seq": base_seq + 3}));
                return Ok(ok_json(200, &serde_json::to_string(&obj).unwrap()));
            }
            for (suffix, value) in HAPPY_ROUTES {
                if path.contains(*suffix) {
                    return Ok(ok_json(200, value));
                }
            }
            Err(format!("unexpected {} {}", req.method, req.url))
        });
        let mut service = SyncService::new(&mut client, "my-proj").with_progress(Box::new(
            move |text, _| progress_2.lock().unwrap().push(text.to_string()),
        ));
        let g = group("web", "com.example.UserController", "UserController", vec![endpoint(HttpMethod::GET, "/api/users")]);
        let _ = service.sync_to_myhope(&[g], None);
        let texts = progress.lock().unwrap().clone();
        assert!(texts.iter().any(|t| t == "开始同步到 MyHope..."));
        assert!(texts.iter().any(|t| t == "校验通过，正在获取工作空间..."));
        assert!(texts.iter().any(|t| t.contains("正在获取分支")));
        assert!(texts.iter().any(|t| t == "同步完成"));
    }

    #[test]
    fn utc_timestamp_formatting() {
        // 1970-01-01T00:00:00Z
        assert_eq!(format_utc(0), "1970-01-01T00:00:00");
        // 2000-01-01T12:34:56Z = 946730096
        assert_eq!(format_utc(946_730_096), "2000-01-01T12:34:56");
        // 2000-01-01T00:14:56Z = 946685696
        assert_eq!(format_utc(946_685_696), "2000-01-01T00:14:56");
        // 2024-02-29（闰年） = 1709164800
        assert_eq!(format_utc(1_709_164_800), "2024-02-29T00:00:00");
        // 2038 之后（i64 安全）
        assert_eq!(format_utc(4_102_444_800), "2100-01-01T00:00:00");
        // 负数（1970 前）
        assert_eq!(format_utc(-86_400), "1969-12-31T00:00:00");
    }

    #[test]
    fn is_request_op_detects_hr_prefix() {
        assert!(is_request_op(&json!({"entity_id": "hr_abc"})));
        assert!(!is_request_op(&json!({"entity_id": "hc_abc"})));
        assert!(!is_request_op(&json!({"entity_id": Value::Null})));
        assert!(!is_request_op(&json!({})));
    }
}
