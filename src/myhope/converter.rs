//! Spring 端点数据到 MyHope 请求数据格式的转换器。
//! 1:1 对应旧插件 `myhope/MyHopeDataConverter.kt`。
//!
//! 负责：
//! - [SpringEndpoint] → [MyHopeRequest]（路径/查询/头/请求体/表单转换）
//! - 快照 items 生成（模块集合/Controller 集合/请求三层，id 带目标目录后缀）
//! - 本地与服务端快照的增量 diff → oplog op 列表（create/update，无 move/delete）
//! - 状态比对（is_request_content_equal 与增量推送共口径）

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::sync::model::{
    generate_entity_id, method_str, placeholder_value_for_type, ControllerGroup, HttpMethod,
    ItemType, MyHopeBody, MyHopeHeader, MyHopeParam, MyHopeRequest, EndpointParameter, ParamSource,
    SnapshotItem, SpringEndpoint,
};

/// 快照 items 序列化契约：`MyHopeBody` 的 null 字段必须保留
/// （服务端 body.contentType / auth 允许 null），故序列化统一走
/// `serde_json::to_value`（不改写为紧凑/丢失 null 的格式）。

/// Spring 端点数据到 MyHope 请求数据格式的转换器（无状态，纯函数集合）。
pub struct MyHopeDataConverter;

impl MyHopeDataConverter {
    /// 将单个 [SpringEndpoint] 转换为 [MyHopeRequest]。
    ///
    /// 转换包括：
    /// - HTTP 方法和路径 → MyHope 请求方法和端点
    /// - 路径参数（如 `/users/{id}`）→ MyHope 参数
    /// - 查询参数 → MyHope 参数
    /// - 请求头参数 → MyHope 请求头
    /// - @RequestBody → JSON 请求体模板
    /// - Content-Type 请求头（根据 consumes 或请求体存在自动设置）
    pub fn to_myhope_request(&self, endpoint: &SpringEndpoint) -> MyHopeRequest {
        let mut params: Vec<MyHopeParam> = Vec::new();
        let mut headers: Vec<MyHopeHeader> = Vec::new();

        // 判断 Content-Type 是否为 form-data 或 urlencoded
        let consumes_lower = endpoint.consumes.join(" ").to_lowercase();
        let is_form_data = consumes_lower.contains("form-data") || consumes_lower.contains("multipart");
        let is_form_url_encoded =
            consumes_lower.contains("urlencoded") || consumes_lower.contains("x-www-form-urlencoded");
        let is_form_like = is_form_data || is_form_url_encoded;

        // 收集 QUERY 参数中需要转为 form body 的字段（当 consumes 为 form-data/urlencoded 时）
        let mut form_body_params: Vec<EndpointParameter> = Vec::new();

        // ---- 路径参数 ----
        // 从 fullPath 中提取 {paramName} 模式的路径变量
        let path_param_names: HashSet<String> =
            extract_path_params(&endpoint.full_path).into_iter().collect();
        for param_name in path_param_names.iter() {
            let endpoint_param = endpoint
                .parameters
                .iter()
                .find(|p| &p.name == param_name && p.source == ParamSource::PATH);
            let value = match endpoint_param {
                Some(ep) => ep
                    .default_value
                    .clone()
                    .unwrap_or_else(|| placeholder_value_for_type(&ep.r#type)),
                None => param_name.clone(), // 无对应参数 → 用参数名自身
            };
            params.push(MyHopeParam {
                key: param_name.clone(),
                value,
                active: true,
            });
        }

        // ---- 查询参数 ----
        // 当 consumes 为 form-data/urlencoded 时，@RequestParam 参数是表单字段，不放入 URL 查询串；
        // MultipartFile 无论是否有 consumes 都转入 form body
        let is_body_method = matches!(
            endpoint.http_method,
            HttpMethod::POST | HttpMethod::PUT | HttpMethod::PATCH
        );
        for ep in endpoint.parameters.iter().filter(|p| p.source == ParamSource::QUERY) {
            // 避免与路径变量重名
            if path_param_names.contains(&ep.name) {
                continue;
            }
            if is_form_like || ep.is_multipart_file {
                form_body_params.push(ep.clone());
            } else if !ep.object_fields.is_empty() {
                // 复杂对象（无 @RequestBody）展开为多个字段参数
                for field in &ep.object_fields {
                    params.push(MyHopeParam {
                        key: field.clone(),
                        value: String::new(),
                        active: true,
                    });
                }
                // POST/PUT/PATCH 中无 @RequestBody 的 POJO 也支持 form 表单传参
                if is_body_method {
                    for field in &ep.object_fields {
                        form_body_params.push(EndpointParameter {
                            name: field.clone(),
                            r#type: "String".into(),
                            source: ParamSource::QUERY,
                            required: false,
                            default_value: None,
                            body_json_skeleton: None,
                            body_json_template: None,
                            object_fields: Vec::new(),
                            is_multipart_file: false,
                        });
                    }
                }
            } else {
                let value = ep
                    .default_value
                    .clone()
                    .unwrap_or_else(|| placeholder_value_for_type(&ep.r#type));
                params.push(MyHopeParam {
                    key: ep.name.clone(),
                    value,
                    active: true,
                });
            }
        }

        // ---- 请求头参数 ----
        for ep in endpoint.parameters.iter().filter(|p| p.source == ParamSource::HEADER) {
            headers.push(MyHopeHeader {
                key: ep.name.clone(),
                value: ep.default_value.clone().unwrap_or_default(),
                active: true,
            });
        }

        // ---- Content-Type 请求头 ----
        let has_request_body = endpoint.parameters.iter().any(|p| p.source == ParamSource::BODY)
            || !form_body_params.is_empty();
        if !endpoint.consumes.is_empty() {
            // 使用 @RequestMapping(consumes = ...) 指定的 Content-Type
            headers.push(MyHopeHeader {
                key: "Content-Type".into(),
                value: endpoint.consumes[0].clone(),
                active: true,
            });
        } else if !form_body_params.is_empty() {
            // form 表单参数 → 默认 application/x-www-form-urlencoded（含 multipart file 时改 multipart/form-data）
            let ct = if form_body_params.iter().any(|p| p.is_multipart_file) {
                "multipart/form-data"
            } else {
                "application/x-www-form-urlencoded"
            };
            headers.push(MyHopeHeader {
                key: "Content-Type".into(),
                value: ct.into(),
                active: true,
            });
        } else if endpoint.parameters.iter().any(|p| p.source == ParamSource::BODY) {
            // @RequestBody 但未指定 consumes → 默认 application/json
            headers.push(MyHopeHeader {
                key: "Content-Type".into(),
                value: "application/json".into(),
                active: true,
            });
        }

        // ---- 请求体 ----
        let body = if !form_body_params.is_empty() {
            let is_multipart = form_body_params.iter().any(|p| p.is_multipart_file);
            let ct = endpoint
                .consumes
                .first()
                .cloned()
                .unwrap_or_else(|| {
                    if is_multipart {
                        "multipart/form-data".into()
                    } else {
                        "application/x-www-form-urlencoded".into()
                    }
                });
            // 当 multipart 模式下同时有 @RequestBody 时，把 JSON 模板也作为 text 字段加入 body
            if is_multipart {
                for bp in endpoint
                    .parameters
                    .iter()
                    .filter(|p| p.source == ParamSource::BODY)
                {
                    let json_value = bp.body_json_template.clone().unwrap_or_else(|| "{}".into());
                    form_body_params.push(EndpointParameter {
                        name: bp.name.clone(),
                        r#type: "String".into(),
                        source: ParamSource::QUERY,
                        required: false,
                        default_value: Some(json_value),
                        body_json_skeleton: None,
                        body_json_template: None,
                        object_fields: Vec::new(),
                        is_multipart_file: false,
                    });
                }
            }
            self.build_form_body(&form_body_params, &ct)
        } else if has_request_body {
            self.build_request_body_template(endpoint)
        } else {
            MyHopeBody::default()
        };

        let display_name = endpoint
            .description
            .as_ref()
            .filter(|d| !d.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| format!("{} {}", method_str(endpoint.http_method), endpoint.full_path));
        MyHopeRequest {
            name: display_name,
            method: method_str(endpoint.http_method).to_string(),
            endpoint: endpoint.full_path.clone(),
            params,
            headers,
            body,
            ..Default::default()
        }
    }

    // ======================== 快照 items 转换 ========================

    /// 将 [ControllerGroup] 列表转换为 myhope 快照 items 扁平数组。
    ///
    /// - 每个 group → 1 个 collection item
    /// - 每个 endpoint → 1 个 request item
    ///
    /// [create_sub_directories] 为 true 时（默认，与设置项一致），在 Controller 集合之上
    /// 按模块名（project.moduleName）增加一层模块集合，形成
    /// 「模块集合(parent=目标) → Controller 集合(parent=模块集合) → 请求」层级；
    /// 同名模块只创建一个模块集合（共享）。moduleName 为空的 Controller 不建模块层
    /// （其 Controller 集合 parent=目标）。为 false 时 Controller 集合直接 parent=目标。
    ///
    /// [target_parent_id] 为同步目标的父级集合 id（用户在选择弹窗中选中的目标集合）；
    /// 为空时模块/Controller 集合挂根级（parent=null），与默认行为一致。
    ///
    /// request 的 params/headers/auth/body 直接复用 [to_myhope_request] 的生成逻辑。
    pub fn to_snapshot_items(
        &self,
        groups: &[ControllerGroup],
        create_sub_directories: bool,
        target_parent_id: Option<&str>,
    ) -> Vec<SnapshotItem> {
        let mut items: Vec<SnapshotItem> = Vec::new();

        // id 生成带目标目录后缀：服务端 id 全局唯一，同一 method+url 推根级和目录 A 必须生成
        // 两个不同 id 实体；加 `@目标目录id`（根级统一 "@root"）后缀保证跨目录唯一，又保证推
        // 同一目录时 id 稳定可复用（同目录重推命中同一实体）。
        let id_suffix = target_parent_id.map(|id| format!("@{id}")).unwrap_or_else(|| "@root".into());

        // 勾选时：先按模块名去重收集模块集合（模块集合 parent=目标，先于其下的 Controller 集合出现）
        let mut module_id_by_module_name: Vec<(String, String)> = Vec::new();
        {
            let mut seen: HashSet<String> = HashSet::new();
            if create_sub_directories {
                for group in groups {
                    if !group.module_name.trim().is_empty() && !seen.contains(&group.module_name) {
                        seen.insert(group.module_name.clone());
                        module_id_by_module_name.push((
                            group.module_name.clone(),
                            generate_entity_id("hc", &format!("module:{}{id_suffix}", group.module_name)),
                        ));
                    }
                }
                for (module_name, module_id) in &module_id_by_module_name {
                    items.push(SnapshotItem::collection(
                        module_id.clone(),
                        target_parent_id.map(str::to_string),
                        Self::sanitize_title(module_name),
                        None,
                    ));
                }
            }
        }

        for group in groups {
            let collection_id =
                generate_entity_id("hc", &format!("{}{id_suffix}", group.controller_qualified_name));
            let collection_raw = if !group.api_tag.as_deref().unwrap_or("").is_empty() {
                group.api_tag.as_deref().unwrap_or("")
            } else if !group.class_level_path.as_deref().unwrap_or("").is_empty() {
                group.class_level_path.as_deref().unwrap_or("")
            } else {
                &group.controller_class_name
            };
            let collection_title = Self::sanitize_title(collection_raw);
            // 模块名非空且开启子目录 → 挂在模块集合下；否则挂到目标（目标为空则根级）
            let controller_parent = if create_sub_directories && !group.module_name.trim().is_empty() {
                module_id_by_module_name
                    .iter()
                    .find(|(name, _)| name == &group.module_name)
                    .map(|(_, id)| id.clone())
            } else {
                target_parent_id.map(str::to_string)
            };
            items.push(SnapshotItem::collection(
                collection_id.clone(),
                controller_parent,
                collection_title,
                None,
            ));

            for endpoint in &group.endpoints {
                // 复用同一构建口径（与状态比对的 build_local_request_item 完全一致），仅补 id/parentId
                let mut req = self.build_local_request_item(endpoint);
                req.id = generate_entity_id(
                    "hr",
                    &format!("{}:{}{id_suffix}", method_str(endpoint.http_method), endpoint.full_path),
                );
                req.parent_id = Some(collection_id.clone());
                items.push(req);
            }
        }
        items
    }

    /// 构建本地端点对应的请求快照项（字段口径与 [to_snapshot_items] 的 request 完全一致）。
    ///
    /// id/parentId 不参与内容对比，仅为满足模型必填而置空。
    /// 供两处复用：同步推送的 items 生成、同步状态的内容比对（服务端 item vs 本地 item）。
    pub fn build_local_request_item(&self, endpoint: &SpringEndpoint) -> SnapshotItem {
        let request = self.to_myhope_request(endpoint);
        SnapshotItem::request(
            String::new(),
            None,
            endpoint
                .description
                .as_ref()
                .filter(|d| !d.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| endpoint.full_path.clone()),
            method_str(endpoint.http_method).to_string(),
            endpoint.full_path.clone(),
            request.params,
            request.headers,
            Some(request.auth),
            Some(request.body),
            endpoint.description.clone(),
        )
    }

    /// 判断服务端 request item 内容与本地端点是否一致。
    ///
    /// 复用 [build_request_update_ops]（与增量推送的 update diff 完全同口径）：
    /// 需要产生任何 update op 即视为不一致。保证「状态为 SYNCED ⇔ 同步对该端点是 no-op」。
    pub fn is_request_content_equal(&self, local: &SnapshotItem, server: &SnapshotItem) -> bool {
        self.build_request_update_ops(local, server).is_empty()
    }

    /// 本地 items 与服务端现有 items 对比，生成最小化 oplog op 列表。
    ///
    /// 判断 create/update **不看 id**：
    /// - **request**：在**同一 parent 集合**（按集合 title 归并）内按 `method + endpoint(fullPath)` 匹配
    ///   → 命中即 update（用服务端实体的真实 id 发 update op；陈旧实体同 method+url 但 id 不同也走 update，不新建）；
    ///   → 未命中 create（用本地 id）。不同集合/目录下的同 method+url **不互相抢占**，各自独立判定。
    /// - **collection**（模块集合 / controller 集合）：不参与 method+url 匹配，按 **title** 在目标目录树内
    ///   匹配 → 命中即 update（用服务端 id）、未命中 create（用本地 id）。
    ///
    /// 匹配范围限定在目标目录树内：根级（[target_parent_id] 为 null）时服务端快照全量参与匹配；否则仅
    /// 限定在 [target_parent_id] 为根的子树内。
    /// 父集合先于子集合/请求处理（父在前），保证父集合 op 先落库。
    /// **不生成 move_entity / delete_entity**（单向推送语义）。update 顶层 parent_id 一律 null。
    #[allow(clippy::too_many_arguments)]
    pub fn build_ops(
        &self,
        local_items: &[SnapshotItem],
        server_items: &[SnapshotItem],
        base_seq: u32,
        branch_id: &str,
        workspace_id: &str,
        author_id: &str,
        target_parent_id: Option<&str>,
    ) -> Vec<Value> {
        let server_by_id: HashMap<&str, &SnapshotItem> =
            server_items.iter().map(|i| (i.id.as_str(), i)).collect();

        // 服务端 items 限定到目标目录树内：targetParentId==null（根级）→ 全量参与匹配（整棵快照树都属于根级）；
        // 否则仅 parentId 链向上可达 targetParentId 的子树
        let server_target_items: Vec<&SnapshotItem> = server_items
            .iter()
            .filter(|i| is_under_target_parent(i, target_parent_id, &server_by_id))
            .collect();

        // 拓扑排序：保证父集合 op 先于子集合/请求 op
        let local_by_id: HashMap<&str, &SnapshotItem> =
            local_items.iter().map(|i| (i.id.as_str(), i)).collect();
        let mut ordered: Vec<&SnapshotItem> = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        fn visit<'a>(
            item: &'a SnapshotItem,
            visited: &mut HashSet<String>,
            ordered: &mut Vec<&'a SnapshotItem>,
            local_by_id: &HashMap<&'a str, &'a SnapshotItem>,
        ) {
            if visited.contains(&item.id) {
                return;
            }
            visited.insert(item.id.clone());
            if let Some(parent_id) = &item.parent_id {
                if let Some(parent) = local_by_id.get(parent_id.as_str()) {
                    if parent.r#type == ItemType::COLLECTION {
                        visit(parent, visited, ordered, local_by_id);
                    }
                }
            }
            ordered.push(item);
        }
        for item in local_items {
            visit(item, &mut visited, &mut ordered, &local_by_id);
        }

        // 服务端 target 目录树内匹配索引（不看 id）：
        // - collection item → 键 title（服务端集合 id 从该索引取）
        // - request item → 按「parent 集合 title」分组，组内键 "method:endpoint"。
        let mut server_collection_by_title: HashMap<&str, &SnapshotItem> = HashMap::new();
        let mut parent_title_by_collection_id: HashMap<&str, &str> = HashMap::new();
        for item in &server_target_items {
            if item.r#type == ItemType::COLLECTION {
                server_collection_by_title.insert(item.title.as_str(), item);
            }
        }
        for item in &server_target_items {
            if item.r#type == ItemType::COLLECTION {
                parent_title_by_collection_id.insert(item.id.as_str(), item.title.as_str());
            }
        }
        let mut server_request_by_parent_title: HashMap<&str, HashMap<String, &SnapshotItem>> =
            HashMap::new();
        for req in server_target_items.iter().filter(|i| i.r#type == ItemType::REQUEST) {
            let parent_title = req
                .parent_id
                .as_deref()
                .and_then(|pid| parent_title_by_collection_id.get(pid).copied())
                .unwrap_or("");
            server_request_by_parent_title
                .entry(parent_title)
                .or_default()
                .insert(
                    compute_match_key(req.method.as_deref(), req.endpoint.as_deref()),
                    req,
                );
        }

        let mut ops: Vec<Value> = Vec::new();
        let mut seq = base_seq;
        // 本地集合 id → 服务端匹配到的实体 id 映射：父集合在服务端已存在（update 用服务端 id）时，
        // 其下新建子集合/请求的 parent 必须指向服务端父 id，否则指向不存在的本地 id。
        let mut local_id_to_server_id: HashMap<String, String> = HashMap::new();
        let branch_id_owned = branch_id.to_string();
        let workspace_id_owned = workspace_id.to_string();
        let author_id_owned = author_id.to_string();

        // 追加一条 op：seq 从 base_seq+1 连续递增，update 顶层 parent_id 一律 null。
        let mut append = |op_type: &str, entity_id: &str, parent_id: Option<&str>, payload: Value| {
            seq += 1;
            let created_at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            ops.push(json!({
                "seq": seq,
                "branch_id": branch_id_owned,
                "op_type": op_type,
                "entity_id": entity_id,
                "parent_id": parent_id,
                "prev_entity_id": Value::Null,
                "payload": payload,
                "author_id": author_id_owned,
                "created_at": created_at,
                "workspace_id": workspace_id_owned,
            }));
        };

        for item in ordered {
            if item.r#type == ItemType::REQUEST {
                // request：在同一 parent 集合内按 method+endpoint 匹配（绝不比较 id）。
                let local_parent_title = item
                    .parent_id
                    .as_deref()
                    .and_then(|pid| local_by_id.get(pid).map(|p| p.title.as_str()));
                let server_item = local_parent_title.and_then(|title| {
                    server_request_by_parent_title
                        .get(title)
                        .and_then(|index| index.get(&compute_match_key(item.method.as_deref(), item.endpoint.as_deref())))
                        .copied()
                });
                if let Some(server_item) = server_item {
                    // 服务端已存在同 method+url → update（用服务端实体真实 id；
                    // 陈旧实体同 method+url 但 id 不同也走这里，不新建、不删）
                    for (op_type, payload) in self.build_request_update_ops(item, server_item) {
                        append(&op_type, &server_item.id, None, payload);
                    }
                } else {
                    // 服务端同 parent 集合内无同 method+url → create（用本地 id，parent 映射到服务端父 id）
                    let parent_id = item
                        .parent_id
                        .as_deref()
                        .map(|pid| resolve_parent(&local_id_to_server_id, pid));
                    append(
                        "create_request",
                        &item.id,
                        parent_id.as_deref(),
                        self.build_create_request_payload(item),
                    );
                }
            } else {
                // collection（模块/controller 集合）：按 title 匹配
                let server_item = server_collection_by_title.get(item.title.as_str()).copied();
                if let Some(server_item) = server_item {
                    // 目标目录下已有同名集合 → 复用（update，用服务端 id），并记录本地→服务端 id 映射
                    local_id_to_server_id.insert(item.id.clone(), server_item.id.clone());
                    for (op_type, payload) in self.build_collection_update_ops(item, server_item) {
                        append(&op_type, &server_item.id, None, payload);
                    }
                } else {
                    // 目标目录下无同名集合 → create（用本地 id，parent 映射到服务端父 id）
                    local_id_to_server_id.insert(item.id.clone(), item.id.clone());
                    let parent_id = item
                        .parent_id
                        .as_deref()
                        .map(|pid| resolve_parent(&local_id_to_server_id, pid));
                    append(
                        "create_collection",
                        &item.id,
                        parent_id.as_deref(),
                        json!({
                            "title": item.title,
                            "description": opt_to_string(&item.description),
                        }),
                    );
                }
            }
        }
        ops
    }

    /// 服务端 [server_items] 中 target 目录树内的 Request item 匹配索引：
    /// `parent 集合 title → (method:endpoint → item)`。
    ///
    /// 与 [build_ops] 的增量 diff 口径一致（request 只在**同一 parent 集合**内按 method+endpoint 匹配，
    /// 不同集合下的同 method+endpoint 不互相抢占）。[target_parent_id] 为 null（根级）时取全量，
    /// 否则仅取该目录子树。匹配仅看 method+endpoint，不看 id。
    pub fn build_server_request_index_by_parent_title(
        &self,
        server_items: &[SnapshotItem],
        target_parent_id: Option<&str>,
    ) -> HashMap<String, HashMap<String, SnapshotItem>> {
        let server_by_id: HashMap<&str, &SnapshotItem> =
            server_items.iter().map(|i| (i.id.as_str(), i)).collect();
        let target_items: Vec<&SnapshotItem> = server_items
            .iter()
            .filter(|i| is_under_target_parent(i, target_parent_id, &server_by_id))
            .collect();
        let collection_title_by_id: HashMap<&str, &str> = target_items
            .iter()
            .filter(|i| i.r#type == ItemType::COLLECTION)
            .map(|i| (i.id.as_str(), i.title.as_str()))
            .collect();
        let mut index: HashMap<String, HashMap<String, SnapshotItem>> = HashMap::new();
        for req in target_items.iter().filter(|i| i.r#type == ItemType::REQUEST) {
            let parent_title = req
                .parent_id
                .as_deref()
                .and_then(|pid| collection_title_by_id.get(pid).copied())
                .unwrap_or("");
            index
                .entry(parent_title.to_string())
                .or_default()
                .insert(compute_match_key(req.method.as_deref(), req.endpoint.as_deref()), (*req).clone());
        }
        index
    }

    /// 生成 create_request 的 payload（必带 title/method/endpoint + 其余白名单字段可为空/默认）。
    ///
    /// 服务端 op 白名单要求 method/endpoint/脚本位/description 均为 String（拒绝 null），
    /// 本地 Option 空串兜底由 [opt_to_string] 统一处理。
    fn build_create_request_payload(&self, item: &SnapshotItem) -> Value {
        json!({
            "title": item.title,
            "method": opt_to_string(&item.method),
            "endpoint": opt_to_string(&item.endpoint),
            "params": to_json_structure(&item.params),
            "headers": to_json_structure(&item.headers),
            "auth": to_json_structure(&item.auth),
            "body": to_json_structure(&item.body),
            "pre_request_script": opt_to_string(&item.pre_request_script),
            "test_script": opt_to_string(&item.test_script),
            "description": opt_to_string(&item.description),
            "request_variables": to_json_structure(&item.request_variables),
        })
    }

    /// 集合字段 diff → update_* op 列表（title / description）。
    fn build_collection_update_ops(
        &self,
        local: &SnapshotItem,
        server: &SnapshotItem,
    ) -> Vec<(String, Value)> {
        let mut updates: Vec<(String, Value)> = Vec::new();
        if local.title != server.title {
            updates.push(("update_title".into(), json!({ "title": local.title })));
        }
        if !descriptions_equal(&local.description, &server.description) {
            updates.push((
                "update_description".into(),
                json!({ "description": opt_to_string(&local.description) }),
            ));
        }
        updates
    }

    /// 请求字段 diff → update_* op 列表（每个变更字段一个 op）。
    fn build_request_update_ops(
        &self,
        local: &SnapshotItem,
        server: &SnapshotItem,
    ) -> Vec<(String, Value)> {
        let mut updates: Vec<(String, Value)> = Vec::new();
        if local.title != server.title {
            updates.push(("update_title".into(), json!({ "title": local.title })));
        }
        if local.method != server.method {
            updates.push(("update_method".into(), json!({ "method": local.method })));
        }
        if local.endpoint != server.endpoint {
            updates.push(("update_endpoint".into(), json!({ "endpoint": local.endpoint })));
        }
        if to_json_structure(&local.params) != to_json_structure(&server.params) {
            updates.push(("update_params".into(), json!({ "params": to_json_structure(&local.params) })));
        }
        if to_json_structure(&local.headers) != to_json_structure(&server.headers) {
            updates.push(("update_headers".into(), json!({ "headers": to_json_structure(&local.headers) })));
        }
        if to_json_structure(&local.body) != to_json_structure(&server.body) {
            updates.push(("update_body".into(), json!({ "body": to_json_structure(&local.body) })));
        }
        if to_json_structure(&local.auth) != to_json_structure(&server.auth) {
            updates.push(("update_auth".into(), json!({ "auth": to_json_structure(&local.auth) })));
        }
        if !descriptions_equal(&local.description, &server.description) {
            updates.push((
                "update_description".into(),
                json!({ "description": opt_to_string(&local.description) }),
            ));
        }
        if to_json_structure(&local.request_variables) != to_json_structure(&server.request_variables)
        {
            updates.push((
                "update_request_variables".into(),
                json!({ "request_variables": to_json_structure(&local.request_variables) }),
            ));
        }
        updates
    }

    /// 替换标题中 myhope/文件系统不友好的字符为下划线。
    pub fn sanitize_title(name: &str) -> String {
        name.chars()
            .map(|c| match c {
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '[' | ']' => '_',
                _ => c,
            })
            .collect()
    }

    // ======================== 辅助方法 ========================

    /// 为包含 [@RequestBody] 的端点构建 JSON 请求体模板。
    ///
    /// 优先使用解析器递归生成的 [EndpointParameter.body_json_template]（含类型推导的占位值），
    /// 若不可用则根据类型名回退为简单占位模板。
    fn build_request_body_template(&self, endpoint: &SpringEndpoint) -> MyHopeBody {
        let body_params: Vec<&EndpointParameter> = endpoint
            .parameters
            .iter()
            .filter(|p| p.source == ParamSource::BODY)
            .collect();
        if body_params.is_empty() {
            return MyHopeBody::default();
        }
        let body_param = body_params[0];

        // 优先使用递归解析的 JSON 模板
        if let Some(tpl) = &body_param.body_json_template {
            return MyHopeBody {
                content_type: Some("application/json".into()),
                body: Some(Value::String(tpl.clone())),
            };
        }

        // 回退：基于类型名简单推断
        let type_hint = &body_param.r#type;
        let body_content: String = match type_hint.as_str() {
            "String" | "java.lang.String" => "\"\"".into(),
            "int" | "Integer" | "java.lang.Integer" => "0".into(),
            "long" | "Long" | "java.lang.Long" => "0".into(),
            "boolean" | "Boolean" | "java.lang.Boolean" => "false".into(),
            "double" | "Double" | "java.lang.Double" => "0.0".into(),
            "float" | "Float" | "java.lang.Float" => "0.0".into(),
            t if t.starts_with("List<") || t.starts_with("Set<") || t.starts_with("Collection<") => {
                "[]".into()
            }
            t if t.starts_with("Map<") => "{}".into(),
            _ => format!("{{\n  \"{}\": {{}}\n}}", body_param.name),
        };
        MyHopeBody {
            content_type: Some("application/json".into()),
            body: Some(Value::String(body_content)),
        }
    }

    /// 为 consumes = multipart/form-data 或 application/x-www-form-urlencoded 的端点
    /// 构建 form 请求体。
    ///
    /// - urlencoded → body = "key=value&k2=v2"（字符串）
    /// - multipart   → body = List<Map>，JSON 数组 `[{key, value, type}]`，符合 MyHope Zod schema
    fn build_form_body(&self, form_params: &[EndpointParameter], content_type: &str) -> MyHopeBody {
        let body: Value = if content_type == "multipart/form-data" {
            // MyHope 的 multipart body 是 FormDataKeyValue 数组
            let arr: Vec<Value> = form_params
                .iter()
                .map(|ep| {
                    let value = ep
                        .default_value
                        .as_ref()
                        .filter(|v| !v.trim().is_empty())
                        .cloned()
                        .unwrap_or_default();
                    let typ = if ep.is_multipart_file { "file" } else { "text" };
                    json!({ "key": ep.name, "value": value, "type": typ })
                })
                .collect();
            Value::Array(arr)
        } else {
            let pairs: Vec<String> = form_params
                .iter()
                .map(|ep| {
                    let value = ep
                        .default_value
                        .as_ref()
                        .filter(|v| !v.trim().is_empty())
                        .cloned()
                        .unwrap_or_default();
                    format!("{}={}", ep.name, value)
                })
                .collect();
            Value::String(pairs.join("&"))
        };
        MyHopeBody {
            content_type: Some(content_type.to_string()),
            body: Some(body),
        }
    }
}

// ======================== 模块级辅助 ========================

/// 将任意嵌套模型对象（如已序列化模型的快照实例）转换为纯 Value 结构。
/// 与快照契约一致：`MyHopeBody` 保留 null 字段，不丢 contentType/auth 空值。
fn to_json_structure<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// 服务端 op 白名单的 String 字段统一空串兜底：Option 为 None（如 request 的 method/endpoint/
/// 脚本位/description）时输出 ""，避免 `null` 触发 422 `invalid_op_payload`。
/// 与 [descriptions_equal] 搭配使用，保证本地 None 与服务端 "" 不会产生永久差异（幂等）。
fn opt_to_string(opt: &Option<String>) -> String {
    opt.as_deref().unwrap_or("").to_string()
}

fn descriptions_equal(a: &Option<String>, b: &Option<String>) -> bool {
    a.as_deref().unwrap_or("") == b.as_deref().unwrap_or("")
}

/// 本地集合 id → 已落库的服务端实体 id；未映射（父尚未处理/新建）时回退到本地 id。
fn resolve_parent(local_id_to_server_id: &HashMap<String, String>, local_parent_id: &str) -> String {
    local_id_to_server_id
        .get(local_parent_id)
        .cloned()
        .unwrap_or_else(|| local_parent_id.to_string())
}

/// 匹配键：request item 用 "method:endpoint"（method+url 判断新增/更新，不看 id）；
/// collection item 不在本函数匹配（走 title 索引）。与旧版 `"$method:$endpoint"` 空值语义一致。
fn compute_match_key(method: Option<&str>, endpoint: Option<&str>) -> String {
    let method = method.unwrap_or("null");
    let endpoint = endpoint.unwrap_or("null");
    format!("{method}:{endpoint}")
}

/// 判断 item 是否位于以 [target_parent_id] 为根的目标目录树内。
///
/// - [target_parent_id] 为 None（根级目标）→ 恒 true：根级=整个 branch 单元，服务端快照的
///   整棵树（含嵌套集合、request）都属于根级范围，全量参与匹配；
/// - 否则沿 parent_id 链向上遍历，能到达 [target_parent_id] 即属于该目录树。
fn is_under_target_parent<'a>(
    item: &'a SnapshotItem,
    target_parent_id: Option<&str>,
    server_by_id: &HashMap<&'a str, &'a SnapshotItem>,
) -> bool {
    let Some(target_parent_id) = target_parent_id else {
        // 根级：不按顶层过滤，全量匹配（嵌套实体也属于根级之下）
        return true;
    };
    let mut current_parent_id = item.parent_id.as_deref();
    while let Some(pid) = current_parent_id {
        if pid.is_empty() {
            break;
        }
        if pid == target_parent_id {
            return true;
        }
        current_parent_id = server_by_id.get(pid).and_then(|i| i.parent_id.as_deref());
    }
    false
}

/// 从路径模板中提取路径变量名。
///
/// 例如 `/users/{userId}/posts/{postId}` → `["userId", "postId"]`
pub fn extract_path_params(path: &str) -> Vec<String> {
    let mut result = Vec::new();
    let bytes = path.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(end) = path[i + 1..].find('}') {
                result.push(path[i + 1..i + 1 + end].to_string());
                i += 1 + end + 1;
                continue;
            }
        }
        i += 1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(module: &str, qualified: &str, class_name: &str) -> ControllerGroup {
        ControllerGroup {
            controller_class_name: class_name.into(),
            controller_qualified_name: qualified.into(),
            class_level_path: Some("/api".into()),
            module_name: module.into(),
            endpoints: vec![],
            api_tag: None,
        }
    }

    fn endpoint(
        name: &str,
        method: HttpMethod,
        full_path: &str,
        params: Vec<EndpointParameter>,
    ) -> SpringEndpoint {
        SpringEndpoint {
            controller_class_name: "UserController".into(),
            controller_class_qualified_name: "com.example.UserController".into(),
            method_name: name.into(),
            http_method: method,
            path: full_path.into(),
            full_path: full_path.into(),
            description: None,
            parameters: params,
            consumes: vec![],
        }
    }

    fn path_param(name: &str) -> EndpointParameter {
        EndpointParameter::new(name.into(), "java.lang.Long".into(), ParamSource::PATH, true)
    }

    fn query_param(name: &str, r#type: &str, with_default: Option<&str>) -> EndpointParameter {
        let mut p = EndpointParameter::new(name.into(), r#type.into(), ParamSource::QUERY, false);
        p.default_value = with_default.map(str::to_string);
        p
    }

    #[test]
    fn path_and_query_params() {
        let converter = MyHopeDataConverter;
        let ep = endpoint(
            "getUser",
            HttpMethod::GET,
            "/api/users/{id}",
            vec![path_param("id"), query_param("page", "Integer", None)],
        );
        let req = converter.to_myhope_request(&ep);
        assert_eq!(req.method, "GET");
        assert_eq!(req.endpoint, "/api/users/{id}");
        assert_eq!(req.params.len(), 2);
        assert_eq!(req.params[0].key, "id");
        assert_eq!(req.params[0].value, "0"); // Long 占位
        assert_eq!(req.params[1].key, "page");
        assert_eq!(req.params[1].value, "0"); // Integer 占位
        assert_eq!(req.body, MyHopeBody::default());
    }

    #[test]
    fn query_default_value_used() {
        let converter = MyHopeDataConverter;
        let ep = endpoint(
            "list",
            HttpMethod::GET,
            "/api/users",
            vec![query_param("status", "String", Some("active"))],
        );
        let req = converter.to_myhope_request(&ep);
        assert_eq!(req.params[0].value, "active");
    }

    #[test]
    fn request_body_uses_json_template() {
        let converter = MyHopeDataConverter;
        let mut body = EndpointParameter::new("payload".into(), "com.example.UserDTO".into(), ParamSource::BODY, true);
        body.body_json_template = Some("{\"name\":\"\"}".into());
        let ep = endpoint("create", HttpMethod::POST, "/api/users", vec![body]);
        let req = converter.to_myhope_request(&ep);
        assert_eq!(req.body.content_type.as_deref(), Some("application/json"));
        assert_eq!(req.body.body.as_ref().unwrap(), &Value::String("{\"name\":\"\"}".into()));
        // Content-Type 头已带 application/json
        assert!(req.headers.iter().any(|h| h.key == "Content-Type" && h.value == "application/json"));
    }

    #[test]
    fn form_urlencoded_body() {
        let converter = MyHopeDataConverter;
        let mut ep = endpoint(
            "form",
            HttpMethod::POST,
            "/api/form",
            vec![query_param("name", "String", None)],
        );
        ep.consumes = vec!["application/x-www-form-urlencoded".into()];
        let req = converter.to_myhope_request(&ep);
        assert_eq!(req.body.content_type.as_deref(), Some("application/x-www-form-urlencoded"));
        assert_eq!(req.body.body.as_ref().unwrap(), &Value::String("name=".into()));
        // 查询参数转入 form body，URL query 为空
        assert!(req.params.is_empty());
    }

    #[test]
    fn multipart_body_marks_file() {
        let converter = MyHopeDataConverter;
        let mut file = query_param("upload", "MultipartFile", None);
        file.is_multipart_file = true;
        let mut ep = endpoint("upload", HttpMethod::POST, "/api/upload", vec![file]);
        ep.consumes = vec!["multipart/form-data".into()];
        let req = converter.to_myhope_request(&ep);
        assert_eq!(req.body.content_type.as_deref(), Some("multipart/form-data"));
        let arr = req.body.body.as_ref().unwrap().as_array().unwrap();
        assert_eq!(arr[0]["key"], "upload");
        assert_eq!(arr[0]["type"], "file");
    }

    #[test]
    fn to_snapshot_items_three_level_with_id_suffix() {
        let converter = MyHopeDataConverter;
        let mut g = group("web", "com.example.UserController", "UserController");
        g.endpoints = vec![endpoint("list", HttpMethod::GET, "/api/users", vec![])];
        let items = converter.to_snapshot_items(&[g], true, Some("ws_col_target"));
        // 1 模块 + 1 controller + 1 request
        assert_eq!(items.len(), 3);
        // 模块集合挂在目标下
        assert_eq!(items[0].r#type, ItemType::COLLECTION);
        assert_eq!(items[0].parent_id.as_deref(), Some("ws_col_target"));
        assert!(items[0].id.starts_with("hc_"));
        // controller 挂在模块下
        assert_eq!(items[1].r#type, ItemType::COLLECTION);
        assert_eq!(items[1].parent_id.as_deref(), Some(items[0].id.as_str()));
        // request 挂在 controller 下
        assert_eq!(items[2].r#type, ItemType::REQUEST);
        assert_eq!(items[2].parent_id.as_deref(), Some(items[1].id.as_str()));
        // 同目标目录重推 id 稳定
        let again = converter.to_snapshot_items(&[group("web", "com.example.UserController", "UserController")], true, Some("ws_col_target"));
        // 检查模块 id 一致（模块集合对 groups 生成）
        assert!(again[0].id == items[0].id);
    }

    #[test]
    fn build_ops_creates_collections_and_request_in_order() {
        let converter = MyHopeDataConverter;
        let mut g = group("web", "com.example.UserController", "UserController");
        g.endpoints = vec![endpoint("list", HttpMethod::GET, "/api/users", vec![])];
        let local = converter.to_snapshot_items(&[g], true, None); // 根级
        let ops = converter.build_ops(&local, &[], 0, "br_1", "ws_1", "user_1", None);
        assert_eq!(ops.len(), 3);
        assert_eq!(ops[0]["op_type"], "create_collection");
        assert_eq!(ops[0]["seq"], 1);
        assert_eq!(ops[1]["op_type"], "create_collection");
        assert_eq!(ops[1]["seq"], 2);
        assert_eq!(ops[2]["op_type"], "create_request");
        assert_eq!(ops[2]["seq"], 3);
        assert_eq!(ops[2]["parent_id"], ops[1]["entity_id"]);
        assert_eq!(ops[2]["workspace_id"], "ws_1");
        assert_ne!(ops[0]["created_at"], Value::Null);
    }

    #[test]
    fn build_ops_reuses_server_ids_for_existing() {
        let converter = MyHopeDataConverter;
        let mut g = group("web", "com.example.UserController", "UserController");
        g.endpoints = vec![endpoint("list", HttpMethod::GET, "/api/users", vec![])];
        let local = converter.to_snapshot_items(&[g], true, None);

        // 服务端已有同名 collection（不同 id），无 request（title 与本地 sanitize 一致："/api"→"_api"）
        let server_module = SnapshotItem::collection("hc_srv_module".into(), None, "web".into(), None);
        let server_collection = SnapshotItem::collection(
            "hc_srv_col".into(),
            Some("hc_srv_module".into()),
            "_api".into(),
            None,
        );
        let server_items = vec![server_module, server_collection];

        let ops = converter.build_ops(&local, &server_items, 10, "br_1", "ws_1", "user_1", None);
        // 模块/controller 集合存在 → update_title/update_description 用服务端 id，或空 diff 则无 op
        // request 不存在 → create_request，parent 指向服务端 controller id
        let create = ops.iter().find(|op| op["op_type"] == "create_request").expect("create_request");
        assert_eq!(create["parent_id"], "hc_srv_col");
    }

    #[test]
    fn request_content_equal_when_same() {
        let converter = MyHopeDataConverter;
        let ep = endpoint("list", HttpMethod::GET, "/api/users", vec![query_param("page", "Integer", Some("1"))]);
        let local = converter.build_local_request_item(&ep);
        let server = {
            let mut s = local.clone();
            s.id = "hr_srv".into();
            s.parent_id = Some("hc_x".into());
            s
        };
        assert!(converter.is_request_content_equal(&local, &server));
        // 改标题后不等
        let mut changed = server.clone();
        changed.title = "Renamed".into();
        assert!(!converter.is_request_content_equal(&local, &changed));
    }

    #[test]
    fn sanitize_title_replaces_special_chars() {
        assert_eq!(MyHopeDataConverter::sanitize_title("a/b:c*d?\"e"), "a_b_c_d__e");
    }

    #[test]
    fn extract_path_params_finds_braces() {
        assert_eq!(
            extract_path_params("/users/{userId}/posts/{postId}"),
            vec!["userId", "postId"]
        );
        assert!(extract_path_params("/users/static").is_empty());
    }

    #[test]
    fn match_key_null_semantics() {
        assert_eq!(compute_match_key(None, Some("/x")), "null:/x");
        assert_eq!(compute_match_key(Some("GET"), None), "GET:null");
        assert_eq!(compute_match_key(Some("GET"), Some("/x")), "GET:/x");
    }

    #[test]
    fn request_body_fallback_by_type() {
        let converter = MyHopeDataConverter;
        let body = EndpointParameter::new("data".into(), "com.example.Foo".into(), ParamSource::BODY, true);
        let ep = endpoint("c", HttpMethod::POST, "/api/c", vec![body]);
        let req = converter.to_myhope_request(&ep);
        assert_eq!(req.body.body.as_ref().unwrap(), &Value::String("{\n  \"data\": {}\n}".into()));
    }
}
