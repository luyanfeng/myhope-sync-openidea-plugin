//! 真实服务端集成检查（面向本地测试服务端，默认 `http://127.0.0.1:3462`）。
//!
//! 用法：`MYHOPE_TOKEN=<api-tok_xxx> cargo run --example integration_check`
//!
//! 环境变量（均可覆盖）：
//! - `MYHOPE_SERVER_URL`  默认 http://127.0.0.1:3462
//! - `MYHOPE_TOKEN`       **必填**——接入 token（本地测试服务端）
//! - `MYHOPE_INSTANCE_ID` 复用指定客户端实例（缺省每次按进程 id 生成）；复用可避免重复 bind
//! - `MYHOPE_WORKSPACE`   默认 ws_demo_1798524316（测试区）
//! - `MYHOPE_MAIN_BRANCH` 默认 main（已导入 Hoppscotch 数据，只读）
//! - `MYHOPE_SYNC_BRANCH` 默认 dev/myhope-sync-integration-<时间戳>；重跑同值可验证 diff 幂等
//!
//! 两阶段：
//! - Phase A（只读）：绑定校验(首次自动 bind 为唯一写) → tokenInfo → 工作空间 → 分支 → 实时水位 →
//!   拉 main 快照 → 用真实快照做本地 buildOps 断言（**不 push**）。
//! - Phase B（端到端写）：SyncService.sync_to_myhope 同步到独立新分支（自动建分支 + 增量 push），
//!   回读快照验证落库；再同步一次验证「无差异 → success=0」幂等。不改动 main。
//!
//! 本示例为 native 直连、不可打包（wasm 下由 host::fetch + secret 占位符负责），故独立于插件本体。
//! 解析层（spring::parser）与同步模型（sync::model）各有一套端点类型（原 Kotlin 仅一份 model 包、
//! 属移植遗留桥接缺口），本示例在本地做字段映射，待命令层（task 4.3）统一。

use std::io::{Read, Write};
use std::net::TcpStream;

use openidea_plugin::{HttpRequest, HttpResponse, mock::MockHost};

use openidea_plugin_myhope_sync::myhope::client::{HttpTransport, MyHopeClient};
use openidea_plugin_myhope_sync::myhope::converter::MyHopeDataConverter;
use openidea_plugin_myhope_sync::settings;
use openidea_plugin_myhope_sync::spring::parser as spring;
use openidea_plugin_myhope_sync::spring::scanner::scan_source;
use openidea_plugin_myhope_sync::sync::model::{self, ItemType, SyncResult};
use openidea_plugin_myhope_sync::sync::service::SyncService;

/// 从环境变量读配置（带默认值）。
fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

// ====================================================================
//  native HTTP 传输（仅 http 协议；测试服务端为明文 http）
// ====================================================================

fn parse_url(url: &str) -> Result<(String, u16, String), String> {
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("仅支持明文 http，收到: {url}"))?;
    let (host_port, path) = match rest.split_once('/') {
        Some((host_port, path)) => (host_port, format!("/{path}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) => (
            host.to_string(),
            port.parse::<u16>().map_err(|e| format!("端口解析失败: {e}"))?,
        ),
        None => (host_port.to_string(), 80),
    };
    Ok((host, port, path))
}

fn native_http_transport() -> HttpTransport {
    Box::new(|req: &HttpRequest| {
        let (host, port, path_and_query) = parse_url(&req.url)?;
        let mut stream =
            TcpStream::connect((host.as_str(), port)).map_err(|e| format!("连接 {host}:{port} 失败: {e}"))?;
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n",
            req.method, path_and_query
        );
        for (name, value) in &req.headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = &req.body {
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).map_err(|e| e.to_string())?;
        if let Some(body) = &req.body {
            stream.write_all(body).map_err(|e| e.to_string())?;
        }
        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&buf);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_ref(), ""));
        let status: u16 = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        Ok(HttpResponse {
            status,
            headers: vec![],
            body: body.as_bytes().to_vec(),
        })
    })
}

// ====================================================================
//  样例 Controller（本地合成，验证 扫描→解析→转换→同步 全链路）
// ====================================================================

const SAMPLE_CONTROLLER: &str = r#"
package com.example.demo;

import org.springframework.web.bind.annotation.*;
import io.swagger.annotations.Api;

@RestController
@RequestMapping(value = "/api/users")
@Api(tags = "用户管理")
public class UserController {

    @GetMapping(value = "/{id}", produces = "application/json")
    public String getUser(@PathVariable(value = "id") Long id,
                          @RequestParam(value = "detail", defaultValue = "true") Boolean detail) {
        return null;
    }

    @PostMapping
    public String createUser(@RequestBody @javax.validation.Valid com.example.demo.UserDTO body) {
        return null;
    }

    @PutMapping(value = "/{id}")
    public String updateUser(@PathVariable Long id,
                             @RequestHeader(value = "X-Client") String client,
                             @RequestBody UserDTO body) {
        return null;
    }

    @DeleteMapping(value = "/{id}")
    public void removeUser(@PathVariable Long id) {
    }
}
"#;

/// 解析层类型 → 同步模型类型（字段同构，映射到 task 4.3 建议统一的模型）。
fn to_model_method(m: spring::HttpMethod) -> model::HttpMethod {
    match m {
        spring::HttpMethod::Get => model::HttpMethod::GET,
        spring::HttpMethod::Post => model::HttpMethod::POST,
        spring::HttpMethod::Put => model::HttpMethod::PUT,
        spring::HttpMethod::Delete => model::HttpMethod::DELETE,
        spring::HttpMethod::Patch => model::HttpMethod::PATCH,
        spring::HttpMethod::Head => model::HttpMethod::HEAD,
        spring::HttpMethod::Options => model::HttpMethod::OPTIONS,
        spring::HttpMethod::Trace => model::HttpMethod::TRACE,
    }
}

fn to_model_source(s: spring::ParamSource) -> model::ParamSource {
    match s {
        spring::ParamSource::Path => model::ParamSource::PATH,
        spring::ParamSource::Query => model::ParamSource::QUERY,
        spring::ParamSource::Body => model::ParamSource::BODY,
        spring::ParamSource::Header => model::ParamSource::HEADER,
    }
}

fn to_model_param(p: spring::EndpointParameter) -> model::EndpointParameter {
    model::EndpointParameter {
        name: p.name,
        r#type: p.r#type,
        source: to_model_source(p.source),
        required: p.required,
        default_value: p.default_value,
        body_json_skeleton: p.body_json_skeleton,
        body_json_template: p.body_json_template,
        object_fields: p.object_fields,
        is_multipart_file: p.is_multipart_file,
    }
}

fn to_model_endpoint(e: spring::SpringEndpoint) -> model::SpringEndpoint {
    model::SpringEndpoint {
        controller_class_name: e.controller_class_name,
        controller_class_qualified_name: e.controller_class_qualified_name,
        method_name: e.method_name,
        http_method: to_model_method(e.http_method),
        path: e.path,
        full_path: e.full_path,
        description: e.description,
        parameters: e.parameters.into_iter().map(to_model_param).collect(),
        consumes: e.consumes,
    }
}

fn sample_groups() -> Vec<model::ControllerGroup> {
    let file = scan_source(SAMPLE_CONTROLLER);
    let index = spring::TypeIndex::default();
    let mut groups = Vec::new();
    for cls in file.classes.iter().filter(|c| spring::is_spring_controller(c)) {
        if let Some(group) = spring::parse_controller_class(cls, &file, "demo-web", &index) {
            groups.push(model::ControllerGroup {
                controller_class_name: group.controller_class_name,
                controller_qualified_name: group.controller_qualified_name,
                class_level_path: group.class_level_path,
                module_name: group.module_name,
                endpoints: group.endpoints.into_iter().map(to_model_endpoint).collect(),
                api_tag: group.api_tag,
            });
        }
    }
    let total: usize = groups.iter().map(|g| g.endpoints.len()).sum();
    eprintln!("[sample] 解析出 {} 个 Controller 分组，端点数: {total}", groups.len());
    groups
}

// ====================================================================

fn main() {
    let server_url = env_or("MYHOPE_SERVER_URL", "http://127.0.0.1:3462");
    let token = std::env::var("MYHOPE_TOKEN").expect("请设置环境变量 MYHOPE_TOKEN=<api-tok_xxx>");
    let workspace_id = env_or("MYHOPE_WORKSPACE", "ws_demo_1798524316");
    let main_branch_name = env_or("MYHOPE_MAIN_BRANCH", "main");
    let sync_branch_name = env_or(
        "MYHOPE_SYNC_BRANCH",
        &format!(
            "dev/myhope-sync-integration-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ),
    );
    let instance_id = env_or("MYHOPE_INSTANCE_ID", &format!("mh_integration_{}", std::process::id()));

    // 设置/storage/secret/通知 走 MockHost（native 无真实 host）；HTTP 走上面的 TcpStream 传输。
    let host = MockHost::install();
    host.set_secret("api-token", &token);
    host.set_setting("serverUrl", &format!("\"{server_url}\""));
    let init_user = settings::get_or_create_myhope_user_id();
    eprintln!("[config] server={server_url} instance={instance_id} user={init_user}");
    eprintln!("[config] workspace={workspace_id} main={main_branch_name} syncBranch={sync_branch_name}");

    let mut client = MyHopeClient::new(&server_url, &token, &instance_id)
        .with_identity(&init_user, "MyHope Sync Integration")
        .with_transport(native_http_transport());

    // ==================================================================
    //  Phase A：只读巡视（首次自动 bind 为唯一写操作）
    // ==================================================================
    eprintln!("\n===== Phase A: 只读校验 =====");

    eprintln!("-- 绑定实例（首次）...");
    let (access_instance_id, user_app_id) = match client.bind_myhope() {
        Ok(b) if b.ok && b.access_instance_id.is_some() && b.user_app_id.is_some() => {
            let acc = b.access_instance_id.clone().unwrap();
            let app = b.user_app_id.clone().unwrap();
            settings::write_back_binding(Some(&acc), Some(&app));
            eprintln!("  绑定成功: acc={acc} app={app}");
            (acc, app)
        }
        Ok(b) => panic!("bind 返回但缺绑定字段: ok={} acc={:?} app={:?}", b.ok, b.access_instance_id, b.user_app_id),
        Err(e) => panic!("bind 失败: {}", e.message),
    };

    eprintln!("-- tokenInfo ...");
    let info = client.token_info().expect("tokenInfo 失败");
    eprintln!(
        "  HTTP200 绑定有效: acc={} app={}",
        info.access_instance_id.as_deref().unwrap_or(""),
        info.user_app_id.as_deref().unwrap_or("")
    );

    eprintln!("-- 工作空间列表 ...");
    let workspaces = client.list_workspaces(&access_instance_id, &user_app_id).expect("listWorkspaces 失败");
    eprintln!("  共 {} 个", workspaces.len());
    for ws in &workspaces {
        eprintln!("   - {} ({}id, default={})", ws.name, ws.id, ws.is_default);
    }
    let target_ws = workspaces
        .iter()
        .find(|ws| ws.id == workspace_id)
        .unwrap_or_else(|| panic!("未找到工作空间 {workspace_id}"));

    eprintln!("-- 分支列表 ...");
    let branches = client.list_branches(&access_instance_id, &user_app_id, 1, 50).expect("listBranches 失败");
    eprintln!("  共 {} 个", branches.len());
    for br in &branches {
        eprintln!("   - {} (id={}, primary={})", br.name, br.id, br.is_primary);
    }
    let main_branch = branches
        .iter()
        .find(|br| br.name == main_branch_name)
        .unwrap_or_else(|| panic!("未找到主分支 {main_branch_name}"));

    eprintln!("-- 实时水位 (main) ...");
    let head = client
        .get_oplog_head(&access_instance_id, &user_app_id, &main_branch.id, &target_ws.id)
        .expect("getOplogHead 失败");
    eprintln!("  current_seq={}", head.current_seq);

    eprintln!("-- 拉取 main 快照 ...");
    let server_items = client
        .get_snapshot(&access_instance_id, &user_app_id, &target_ws.id, &main_branch.id, None)
        .expect("getSnapshot 失败");
    let coll = server_items.iter().filter(|i| i.r#type == ItemType::COLLECTION).count();
    let reqs = server_items.iter().filter(|i| i.r#type == ItemType::REQUEST).count();
    eprintln!("  共 {} items（集合 {coll} / 请求 {reqs}）", server_items.len());

    eprintln!("-- 本地 buildOps 对照（只读，不 push）...");
    let converter = MyHopeDataConverter;
    let local = converter.to_snapshot_items(&sample_groups(), settings::create_sub_directory(), None);
    let author = settings::get_or_create_myhope_user_id();
    let ops = converter.build_ops(&local, &server_items, head.current_seq, &main_branch.id, &target_ws.id, &author, None);
    let op_type = |o: &serde_json::Value, t: &str| o["op_type"] == t;
    eprintln!(
        "  本地 items={} → ops={}（create_collection={}, create_request={}, update_*={}）",
        local.len(),
        ops.len(),
        ops.iter().filter(|o| op_type(o, "create_collection")).count(),
        ops.iter().filter(|o| op_type(o, "create_request")).count(),
        ops.iter()
            .filter(|o| o["op_type"].as_str().is_some_and(|t| t.starts_with("update_")))
            .count(),
    );
    if ops.iter().all(|o| op_type(o, "create_collection") || op_type(o, "create_request")) {
        eprintln!("  OK：main 内未发现同名请求，全部为增量 create（符合预期：样例端点与 Hoppscotch 导入不同名）");
    }

    // ==================================================================
    //  Phase B：端到端同步到独立新分支（含 push）
    // ==================================================================
    eprintln!("\n===== Phase B: 端到端同步到新分支（写） =====");
    settings::set_project_workspace_id(&target_ws.id);
    settings::set_project_branch_name(&sync_branch_name);

    let groups = sample_groups();
    let result = {
        let mut service = SyncService::new(&mut client, "integration-project");
        let r = service.sync_to_myhope(&groups, None);
        print_result("第一次同步", &r);
        r
    };
    assert!(result.is_success(), "端到端同步失败: {:?}", result.errors);
    assert!(
        result.requests_created >= 4 && result.collections_created >= 2,
        "预期至少 4 个请求、2 个集合被创建，实得 c={} r={}",
        result.collections_created,
        result.requests_created
    );

    // 回读新分支快照，验证落库
    let branches_after = client.list_branches(&access_instance_id, &user_app_id, 1, 50).expect("listBranches 失败");
    let sync_branch = branches_after
        .iter()
        .find(|br| br.name == sync_branch_name)
        .unwrap_or_else(|| panic!("同步分支 {sync_branch_name} 未出现"));
    let new_items = client
        .get_snapshot(&access_instance_id, &user_app_id, &target_ws.id, &sync_branch.id, None)
        .expect("回读新分支快照失败");
    let new_reqs = new_items.iter().filter(|i| i.r#type == ItemType::REQUEST).count();
    let new_coll = new_items.iter().filter(|i| i.r#type == ItemType::COLLECTION).count();
    eprintln!("  新分支快照: {} items（集合 {new_coll} / 请求 {new_reqs}）", new_items.len());
    assert!(new_reqs >= 4 && new_coll >= 2, "新分支落库数据不符预期");

    // 幂等验证：再次同步应无差异（success=0）
    let result2 = {
        let mut service2 = SyncService::new(&mut client, "integration-project");
        let r = service2.sync_to_myhope(&groups, None);
        print_result("第二次同步（幂等）", &r);
        r
    };
    assert!(result2.is_success(), "幂等同步失败: {:?}", result2.errors);
    assert_eq!(result2.success, 0, "再次同步应无差异（success=0），实得 {}", result2.success);

    eprintln!(
        "\n[OK] 集成验证全部通过。本地服务端: {server_url}，工作空间: {}，新分支: {sync_branch_name}",
        target_ws.id
    );
}

fn print_result(label: &str, r: &SyncResult) {
    eprintln!(
        "  {label}: total={} success={} failed={} collectionsCreated={} requestsCreated={} requestsUpdated={} errors={:?}",
        r.total, r.success, r.failed, r.collections_created, r.requests_created, r.requests_updated, r.errors
    );
}
