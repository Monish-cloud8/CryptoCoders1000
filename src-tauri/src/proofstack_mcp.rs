//! Opt-in, loopback-only Streamable HTTP MCP server for local FlagForge AI state.
//!
//! The listener is created only after a local Tauri command starts it. Remote
//! clients can read saved state and submit proposals, but only local commands
//! can approve proposals and call an existing FlagForge AI action.

use rand::RngCore;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::Emitter;

pub const MCP_PROTOCOL_VERSION: &str = "2025-11-25";
const MCP_ENDPOINT_PATH: &str = "/mcp";
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_PENDING_PROPOSALS: usize = 64;
const MAX_PROPOSAL_OUTCOMES: usize = 50;
const MAX_SWARM_MESSAGES: usize = 50;
const MAX_PROOF_CHECK_RUNS: usize = 20;
const SOCKET_TIMEOUT: Duration = Duration::from_secs(3);

static SERVER: OnceLock<Mutex<Option<ServerHandle>>> = OnceLock::new();
static APPROVALS: OnceLock<Arc<Mutex<ApprovalStore>>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    pub running: bool,
    pub endpoint: Option<String>,
    /// Returned only through the local Tauri command surface.
    pub token: Option<String>,
    pub protocol_version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingProposal {
    pub id: String,
    pub tool: String,
    pub arguments: Value,
    pub summary: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalOutcome {
    pub id: String,
    pub tool: String,
    pub arguments: Value,
    pub summary: String,
    pub created_at: u64,
    pub resolved_at: u64,
    pub status: String,
    pub result: Option<Value>,
}

struct ServerContext {
    endpoint: String,
    token: String,
    app: tauri::AppHandle,
    running: AtomicBool,
    stop: AtomicBool,
    approvals: Arc<Mutex<ApprovalStore>>,
}

#[derive(Default)]
struct ApprovalStore {
    pending: VecDeque<PendingProposal>,
    outcomes: VecDeque<ProposalOutcome>,
}

struct ServerHandle {
    context: Arc<ServerContext>,
    thread: Option<JoinHandle<()>>,
}

fn server_slot() -> &'static Mutex<Option<ServerHandle>> {
    SERVER.get_or_init(|| Mutex::new(None))
}

fn approval_store() -> Arc<Mutex<ApprovalStore>> {
    APPROVALS
        .get_or_init(|| Arc::new(Mutex::new(ApprovalStore::default())))
        .clone()
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn active_context() -> Option<Arc<ServerContext>> {
    lock(server_slot())
        .as_ref()
        .filter(|handle| handle.context.running.load(Ordering::Acquire))
        .map(|handle| handle.context.clone())
}

fn inactive_status() -> McpServerStatus {
    McpServerStatus {
        running: false,
        endpoint: None,
        token: None,
        protocol_version: MCP_PROTOCOL_VERSION.to_string(),
    }
}

fn status_for(context: &ServerContext) -> McpServerStatus {
    let running = context.running.load(Ordering::Acquire);
    McpServerStatus {
        running,
        endpoint: running.then(|| context.endpoint.clone()),
        token: running.then(|| context.token.clone()),
        protocol_version: MCP_PROTOCOL_VERSION.to_string(),
    }
}

fn stop_handle(mut handle: ServerHandle) {
    handle.context.stop.store(true, Ordering::Release);
    handle.context.running.store(false, Ordering::Release);
    if let Some(join) = handle.thread.take() {
        let _ = join.join();
    }
}

fn generate_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let mut token = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut token, "{byte:02x}");
    }
    token
}

#[tauri::command]
pub fn proofstack_mcp_start(app: tauri::AppHandle) -> Result<McpServerStatus, String> {
    let mut slot = lock(server_slot());
    if let Some(handle) = slot.as_ref() {
        if handle.context.running.load(Ordering::Acquire) {
            return Ok(status_for(&handle.context));
        }
    }
    if let Some(stale) = slot.take() {
        stop_handle(stale);
    }

    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|_| "FlagForge AI could not start its local MCP listener.".to_string())?;
    let address = listener
        .local_addr()
        .map_err(|_| "FlagForge AI could not read its local MCP address.".to_string())?;
    listener
        .set_nonblocking(true)
        .map_err(|_| "FlagForge AI could not configure its local MCP listener.".to_string())?;

    let context = Arc::new(ServerContext {
        endpoint: format!("http://127.0.0.1:{}{MCP_ENDPOINT_PATH}", address.port()),
        token: generate_token(),
        app,
        running: AtomicBool::new(true),
        stop: AtomicBool::new(false),
        approvals: approval_store(),
    });
    let thread_context = context.clone();
    let join = thread::Builder::new()
        .name("proofstack-mcp-http".into())
        .spawn(move || serve(listener, thread_context))
        .map_err(|_| "FlagForge AI could not start its local MCP worker.".to_string())?;
    *slot = Some(ServerHandle {
        context: context.clone(),
        thread: Some(join),
    });
    Ok(status_for(&context))
}

#[tauri::command]
pub fn proofstack_mcp_status() -> McpServerStatus {
    active_context()
        .as_deref()
        .map(status_for)
        .unwrap_or_else(inactive_status)
}

#[tauri::command]
pub fn proofstack_mcp_stop() -> McpServerStatus {
    if let Some(handle) = lock(server_slot()).take() {
        stop_handle(handle);
    }
    inactive_status()
}

#[tauri::command]
pub fn proofstack_mcp_pending() -> Vec<PendingProposal> {
    lock(&approval_store()).pending.iter().cloned().collect()
}

#[tauri::command]
pub fn proofstack_mcp_outcomes() -> Vec<ProposalOutcome> {
    lock(&approval_store())
        .outcomes
        .iter()
        .rev()
        .cloned()
        .collect()
}

#[tauri::command]
pub fn proofstack_mcp_reject(id: String) -> Result<ProposalOutcome, String> {
    let approvals = approval_store();
    let proposal = remove_pending(&approvals, &id)?;
    let outcome = ProposalOutcome {
        id: proposal.id,
        tool: proposal.tool,
        arguments: proposal.arguments,
        summary: proposal.summary,
        created_at: proposal.created_at,
        resolved_at: crate::store::now_millis(),
        status: "rejected".to_string(),
        result: None,
    };
    record_outcome(&approvals, outcome.clone());
    Ok(outcome)
}

#[tauri::command]
pub async fn proofstack_mcp_approve(
    app: tauri::AppHandle,
    id: String,
) -> Result<ProposalOutcome, String> {
    let approvals = approval_store();
    let proposal = remove_pending(&approvals, &id)?;
    let execution_proposal = proposal.clone();
    let applied = match tauri::async_runtime::spawn_blocking(move || {
        apply_proposal(&app, &execution_proposal)
    })
    .await
    {
        Ok(result) => result,
        Err(_) => Err("The approved action did not finish.".to_string()),
    };
    let outcome = ProposalOutcome {
        id: proposal.id,
        tool: proposal.tool,
        arguments: proposal.arguments,
        summary: proposal.summary,
        created_at: proposal.created_at,
        resolved_at: crate::store::now_millis(),
        status: if applied.is_ok() {
            "approved"
        } else {
            "failed"
        }
        .to_string(),
        result: Some(match applied {
            Ok(value) => value,
            Err(error) => json!({ "error": error }),
        }),
    };
    record_outcome(&approvals, outcome.clone());
    Ok(outcome)
}

#[tauri::command]
pub async fn proofstack_mcp_request(request: Value) -> Result<Value, String> {
    let context =
        active_context().ok_or_else(|| "Start the local MCP server first.".to_string())?;
    let body = serde_json::to_vec(&request)
        .map_err(|_| "The MCP request could not be encoded as JSON.".to_string())?;
    if body.len() > MAX_BODY_BYTES {
        return Err("The MCP request is larger than the local server limit.".to_string());
    }
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let endpoint = context.endpoint.clone();
    let token = context.token.clone();
    tauri::async_runtime::spawn_blocking(move || request_over_http(body, method, endpoint, token))
        .await
        .map_err(|_| "The local MCP HTTP request did not finish.".to_string())?
}

fn request_over_http(
    body: Vec<u8>,
    method: String,
    endpoint: String,
    token: String,
) -> Result<Value, String> {
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|_| "The local MCP client could not be initialized.".to_string())?;
    let mut call = client
        .post(endpoint)
        .bearer_auth(token)
        .header("Accept", "application/json, text/event-stream")
        .header("Content-Type", "application/json")
        .body(body);
    if method != "initialize" {
        call = call.header("MCP-Protocol-Version", MCP_PROTOCOL_VERSION);
    }
    let mut response = call
        .send()
        .map_err(|_| "The local MCP HTTP request failed.".to_string())?;
    if !response.status().is_success() {
        return Err(format!(
            "The local MCP server returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    if response.status().as_u16() == 202 {
        return Ok(json!({ "accepted": true }));
    }
    if response
        .content_length()
        .is_some_and(|length| length as usize > MAX_RESPONSE_BYTES)
    {
        return Err("The MCP response is larger than the local client limit.".to_string());
    }
    let mut bytes = Vec::new();
    response
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "The local MCP response could not be read.".to_string())?;
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err("The MCP response is larger than the local client limit.".to_string());
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "The local MCP server returned a non-JSON response.".to_string())
}

fn remove_pending(approvals: &Mutex<ApprovalStore>, id: &str) -> Result<PendingProposal, String> {
    let mut store = lock(approvals);
    let index = store
        .pending
        .iter()
        .position(|proposal| proposal.id == id)
        .ok_or_else(|| "That MCP proposal is no longer pending.".to_string())?;
    store
        .pending
        .remove(index)
        .ok_or_else(|| "That MCP proposal is no longer pending.".to_string())
}

fn record_outcome(approvals: &Mutex<ApprovalStore>, outcome: ProposalOutcome) {
    let mut store = lock(approvals);
    store.outcomes.push_back(outcome);
    while store.outcomes.len() > MAX_PROPOSAL_OUTCOMES {
        store.outcomes.pop_front();
    }
}

fn apply_proposal(app: &tauri::AppHandle, proposal: &PendingProposal) -> Result<Value, String> {
    match proposal.tool.as_str() {
        "request_swarm_message" => {
            let args = &proposal.arguments;
            let workspace_configuration_id = string_arg(args, "workspaceConfigurationId")?;
            let recipient_agent_ids = string_array_arg(args, "recipientAgentIds")?;
            let content = string_arg(args, "content")?;
            let urgent = args.get("urgent").and_then(Value::as_bool);
            let dashboard = super::send_swarm_message(
                app.clone(),
                workspace_configuration_id,
                recipient_agent_ids,
                content,
                urgent,
            )?;
            serde_json::to_value(dashboard)
                .map_err(|_| "The approved ProofSwarm result could not be encoded.".to_string())
        }
        "request_workspace_start" => {
            let workspace_configuration_id =
                string_arg(&proposal.arguments, "workspaceConfigurationId")?;
            let workspace = super::load_workspace(app)?;
            let configuration = workspace
                .workspace_configurations
                .iter()
                .find(|configuration| configuration.id == workspace_configuration_id)
                .ok_or_else(|| "That workspace is no longer saved in FlagForge AI.".to_string())?;
            if configuration.product_mode != crate::workspaces::ProductMode::ProofSpace {
                return Err(
                    "Only a saved ProofSpace workspace can be started by this proposal."
                        .to_string(),
                );
            }
            let summary = super::launch_workspace_sessions(
                app.clone(),
                &workspace_configuration_id,
                120,
                32,
            )?;
            serde_json::to_value(summary)
                .map_err(|_| "The workspace start result could not be encoded.".to_string())
        }
        "request_proofcheck_scan" => {
            let workspace_id = string_arg(&proposal.arguments, "workspaceId")?;
            let mode = scan_mode_arg(&proposal.arguments)?;
            if !super::load_workspace(app)?
                .proofcheck_workspaces
                .iter()
                .any(|workspace| workspace.id == workspace_id)
            {
                return Err("That ProofCheck workspace is no longer saved.".to_string());
            }
            let scan =
                super::start_proofcheck_scan(app.clone(), workspace_id, mode, Some(false), None)?;
            serde_json::to_value(scan)
                .map_err(|_| "The ProofCheck scan result could not be encoded.".to_string())
        }
        "request_navigation" => {
            let args = &proposal.arguments;
            let route = string_arg(args, "route")?;
            validate_navigation_target(app, &route, args)?;
            let payload = json!({
                "id": proposal.id,
                "route": route,
                "projectId": args.get("projectId").cloned().unwrap_or(Value::Null),
                "workspaceConfigurationId": args.get("workspaceConfigurationId").cloned().unwrap_or(Value::Null),
            });
            app.emit("proofstack-mcp-navigation-request", payload.clone())
                .map_err(|_| {
                    "FlagForge AI could not deliver the approved navigation request.".to_string()
                })?;
            Ok(payload)
        }
        _ => Err("That MCP proposal does not map to a supported local action.".to_string()),
    }
}

fn enqueue_proposal(
    context: &ServerContext,
    tool: &str,
    arguments: Value,
    summary: String,
) -> Result<PendingProposal, String> {
    let mut store = lock(&context.approvals);
    if store.pending.len() >= MAX_PENDING_PROPOSALS {
        return Err("The local MCP approval queue is full.".to_string());
    }
    let proposal = PendingProposal {
        id: uuid::Uuid::new_v4().to_string(),
        tool: tool.to_string(),
        arguments,
        summary,
        created_at: crate::store::now_millis(),
    };
    store.pending.push_back(proposal.clone());
    Ok(proposal)
}

fn validate_navigation_target(
    app: &tauri::AppHandle,
    route: &str,
    arguments: &Value,
) -> Result<(), String> {
    if !matches!(
        route,
        "dashboard" | "proofspace" | "proofswarm" | "proofcheck" | "agent-chat"
    ) {
        return Err("That navigation destination is not supported.".to_string());
    }
    if arguments.get("workspaceConfigurationId").is_some()
        && !matches!(route, "proofspace" | "proofswarm")
    {
        return Err(
            "A workspace can only be attached to its matching ProofSpace or ProofSwarm view."
                .to_string(),
        );
    }
    let workspace = super::load_workspace(app)?;
    let configuration = if let Some(workspace_id) = arguments
        .get("workspaceConfigurationId")
        .and_then(Value::as_str)
    {
        Some(
            workspace
                .workspace_configurations
                .iter()
                .find(|configuration| configuration.id == workspace_id)
                .ok_or_else(|| "That workspace is no longer saved in FlagForge AI.".to_string())?,
        )
    } else {
        None
    };
    if let Some(project_id) = arguments.get("projectId").and_then(Value::as_str) {
        let configuration = configuration.ok_or_else(|| {
            "A project navigation request must include its saved workspace ID.".to_string()
        })?;
        if !workspace
            .projects
            .iter()
            .any(|project| project.id == project_id)
        {
            return Err("That project is no longer saved in FlagForge AI.".to_string());
        }
        if configuration.project_id != project_id {
            return Err("That project does not belong to the selected workspace.".to_string());
        }
    }
    if let Some(configuration) = configuration {
        if !workspace
            .projects
            .iter()
            .any(|project| project.id == configuration.project_id)
        {
            return Err("The selected workspace's project is no longer saved.".to_string());
        }
        match route {
            "proofspace"
                if configuration.product_mode != crate::workspaces::ProductMode::ProofSpace =>
            {
                return Err("That workspace belongs to ProofSwarm, not ProofSpace.".to_string());
            }
            "proofswarm"
                if configuration.product_mode != crate::workspaces::ProductMode::ProofSwarm =>
            {
                return Err("That workspace belongs to ProofSpace, not ProofSwarm.".to_string());
            }
            _ => {}
        }
    }
    Ok(())
}

fn call_tool(context: &ServerContext, name: &str, arguments: &Value) -> Result<Value, String> {
    validate_tool_call(name, arguments)?;
    match name {
        "get_projects_and_workspaces" => projects_and_workspaces(context),
        "get_swarm_status" => swarm_status(context),
        "get_swarm_messages" => swarm_messages(context, arguments),
        "get_proofcheck_results" => proofcheck_results(context, arguments),
        "request_swarm_message" => propose_swarm_message(context, arguments),
        "request_workspace_start" => propose_workspace_start(context, arguments),
        "request_proofcheck_scan" => propose_proofcheck_scan(context, arguments),
        "request_navigation" => propose_navigation(context, arguments),
        _ => Err("That MCP tool is not available in FlagForge AI.".to_string()),
    }
}

fn projects_and_workspaces(context: &ServerContext) -> Result<Value, String> {
    let workspace = super::load_workspace(&context.app)?;
    let sessions = super::session_manager(&context.app).list_sessions();
    let projects = workspace
        .projects
        .iter()
        .take(100)
        .map(|project| {
            json!({
                "id": project.id,
                "name": project.name,
                "lastOpenedAt": project.last_opened_at,
                "languages": project.languages,
                "frameworks": project.frameworks,
                "isGitRepository": project.is_git_repository,
                "folderAccessible": project.folder_accessible,
            })
        })
        .collect::<Vec<_>>();
    let configurations = workspace
        .workspace_configurations
        .iter()
        .take(100)
        .map(|configuration| {
            json!({
                "id": configuration.id,
                "projectId": configuration.project_id,
                "name": configuration.name,
                "productMode": configuration.product_mode,
                "lastOpenedAt": configuration.last_opened_at,
                "terminalCount": configuration.terminals.len(),
                "startupMode": configuration.concurrency.startup_mode,
            })
        })
        .collect::<Vec<_>>();
    let session_rows = sessions
        .iter()
        .take(100)
        .map(|session| {
            json!({
                "id": session.id,
                "projectId": session.project_id,
                "workspaceConfigurationId": session.workspace_configuration_id,
                "terminalConfigurationId": session.terminal_configuration_id,
                "runtimeName": session.runtime_name,
                "status": format!("{:?}", session.status),
                "startedAt": session.started_at,
                "completedAt": session.completed_at,
                "exitCode": session.exit_code,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "projects": projects,
        "workspaces": configurations,
        "sessions": session_rows,
        "projectCount": workspace.projects.len(),
        "workspaceCount": workspace.workspace_configurations.len(),
        "sessionCount": sessions.len(),
        "migrationWarnings": workspace.migration_warnings.iter().take(10).map(|item| bounded_text(item, 500)).collect::<Vec<_>>(),
    }))
}

fn swarm_status(context: &ServerContext) -> Result<Value, String> {
    let workspace = super::load_workspace(&context.app)?;
    let mut runs = workspace.swarm_runs.iter().collect::<Vec<_>>();
    runs.sort_by_key(|run| std::cmp::Reverse(run.created_at));
    let run_rows = runs
        .into_iter()
        .take(50)
        .map(|run| {
            let tasks = workspace.swarm_tasks.iter().filter(|task| task.swarm_id == run.id).collect::<Vec<_>>();
            let agents = workspace.swarm_agents.iter().filter(|agent| agent.swarm_id == run.id).collect::<Vec<_>>();
            let messages = workspace.swarm_messages.iter().filter(|message| message.swarm_id == run.id).count();
            json!({
                "id": run.id,
                "workspaceConfigurationId": run.workspace_configuration_id,
                "projectId": run.project_id,
                "name": bounded_text(&run.name, 160),
                "status": format!("{:?}", run.status),
                "createdAt": run.created_at,
                "updatedAt": run.updated_at,
                "taskCount": tasks.len(),
                "agentCount": agents.len(),
                "messageCount": messages,
                "tasks": tasks.iter().take(100).map(|task| json!({ "id": task.id, "title": bounded_text(&task.title, 200), "role": format!("{:?}", task.role), "status": format!("{:?}", task.status) })).collect::<Vec<_>>(),
                "agents": agents.iter().take(30).map(|agent| json!({ "id": agent.id, "handle": agent.handle, "role": format!("{:?}", agent.role), "status": format!("{:?}", agent.status), "lastActivityAt": agent.last_activity_at })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({ "runs": run_rows, "runCount": workspace.swarm_runs.len() }))
}

fn swarm_messages(context: &ServerContext, arguments: &Value) -> Result<Value, String> {
    let workspace = super::load_workspace(&context.app)?;
    let selected_id = arguments
        .get("swarmId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| {
            workspace
                .swarm_runs
                .iter()
                .max_by_key(|run| run.created_at)
                .map(|run| run.id.clone())
        });
    let Some(swarm_id) = selected_id else {
        return Ok(json!({ "swarmId": null, "messages": [], "totalCount": 0, "olderCount": 0 }));
    };
    if !workspace.swarm_runs.iter().any(|run| run.id == swarm_id) {
        return Err("That ProofSwarm run is not in the saved workspace.".to_string());
    }
    let mut messages = workspace
        .swarm_messages
        .iter()
        .filter(|message| message.swarm_id == swarm_id)
        .collect::<Vec<_>>();
    messages.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then(left.id.cmp(&right.id))
    });
    let total_count = messages.len();
    let limit = arguments.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
    let start = total_count.saturating_sub(limit.min(MAX_SWARM_MESSAGES));
    let rows = messages[start..]
        .iter()
        .map(|message| {
            json!({
                "id": message.id,
                "senderAgentId": message.sender_agent_id,
                "userOrigin": message.user_origin,
                "recipientAgentIds": message.recipient_agent_ids,
                "type": format!("{:?}", message.message_type),
                "subject": bounded_text(&crate::credentials::redact(&message.subject), 300),
                "content": bounded_text(&crate::credentials::redact(&message.content), 3000),
                "priority": format!("{:?}", message.priority),
                "createdAt": message.created_at,
                "deliveryState": message.delivery_state,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "swarmId": swarm_id,
        "messages": rows,
        "totalCount": total_count,
        "olderCount": start,
    }))
}

fn proofcheck_results(context: &ServerContext, arguments: &Value) -> Result<Value, String> {
    let workspace = super::load_workspace(&context.app)?;
    let limit = arguments.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
    let mut runs = workspace.proofcheck_runs.iter().collect::<Vec<_>>();
    runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));
    let run_rows = runs
        .into_iter()
        .take(limit.min(MAX_PROOF_CHECK_RUNS))
        .map(|run| {
            json!({
                "id": run.id,
                "number": run.number,
                "projectId": run.project_id,
                "targetOrigin": run.target_origin,
                "preset": format!("{:?}", run.preset),
                "status": format!("{:?}", run.status),
                "startedAt": run.started_at,
                "finishedAt": run.finished_at,
                "pagesDiscovered": run.pages_discovered,
                "pagesTested": run.pages_tested,
                "checksCompleted": run.checks_completed,
                "checksSkipped": run.checks_skipped,
                "coveragePct": run.coverage_pct,
                "score": run.score,
                "verdict": run.verdict.map(|value| format!("{:?}", value)),
                "summary": run.summary.as_deref().map(|value| bounded_text(&crate::credentials::redact(value), 1000)),
                "failureReason": run.failure_reason.as_deref().map(|value| bounded_text(&crate::credentials::redact(value), 500)),
                "findingCount": run.findings.len(),
                "findings": run.findings.iter().take(30).map(|finding| json!({
                    "id": finding.id,
                    "title": bounded_text(&crate::credentials::redact(&finding.title), 240),
                    "severity": format!("{:?}", finding.severity),
                    "category": format!("{:?}", finding.category),
                    "status": format!("{:?}", finding.status),
                    "page": bounded_text(&finding.page, 300),
                    "impact": bounded_text(&crate::credentials::redact(&finding.impact), 500),
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    let proofcheck_workspaces = workspace
        .proofcheck_workspaces
        .iter()
        .take(50)
        .map(|proof_workspace| {
            let mut scans = proof_workspace.scans.iter().collect::<Vec<_>>();
            scans.sort_by_key(|scan| std::cmp::Reverse(scan.started_at));
            json!({
                "id": proof_workspace.id,
                "name": proof_workspace.name,
                "folderAccessible": proof_workspace.folder_accessible,
                "lastScanAt": proof_workspace.last_scan_at,
                "scans": scans.into_iter().take(5).map(|scan| json!({
                    "id": scan.id,
                    "number": scan.number,
                    "mode": format!("{:?}", scan.mode),
                    "status": format!("{:?}", scan.status),
                    "completionStatus": format!("{:?}", scan.completion_status),
                    "startedAt": scan.started_at,
                    "finishedAt": scan.finished_at,
                    "findingCount": scan.findings.len(),
                    "findingsOmitted": scan.findings.len().saturating_sub(30),
                    "findings": scan.findings.iter().take(30).map(|finding| json!({
                        "id": finding.id,
                        "code": finding.code,
                        "category": format!("{:?}", finding.category),
                        "title": bounded_text(&crate::credentials::redact(&finding.title), 240),
                        "description": bounded_text(&crate::credentials::redact(&finding.description), 600),
                        "severity": format!("{:?}", finding.severity),
                        "confidence": finding.confidence,
                        "status": format!("{:?}", finding.status),
                        "triage": format!("{:?}", finding.triage),
                        "file": finding.file.as_deref().map(|value| bounded_text(value, 300)),
                        "startLine": finding.start_line,
                        "cweId": finding.cwe_id,
                        "knownExploited": finding.known_exploited,
                        "recommendation": bounded_text(&crate::credentials::redact(&finding.recommendation), 600),
                    })).collect::<Vec<_>>(),
                    "filesAnalyzed": scan.files_analyzed,
                    "dependenciesChecked": scan.dependencies_checked,
                    "routesTested": scan.routes_tested,
                    "repoModified": scan.repo_modified,
                    "summary": scan.summary.as_deref().map(|value| bounded_text(&crate::credentials::redact(value), 1000)),
                    "failureReason": scan.failure_reason.as_deref().map(|value| bounded_text(&crate::credentials::redact(value), 500)),
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "runs": run_rows,
        "runCount": workspace.proofcheck_runs.len(),
        "workspaces": proofcheck_workspaces,
        "workspaceCount": workspace.proofcheck_workspaces.len(),
    }))
}

fn propose_swarm_message(context: &ServerContext, arguments: &Value) -> Result<Value, String> {
    let workspace_configuration_id = string_arg(arguments, "workspaceConfigurationId")?;
    let recipient_agent_ids = string_array_arg(arguments, "recipientAgentIds")?;
    let content = crate::credentials::redact(&string_arg(arguments, "content")?);
    let urgent = arguments
        .get("urgent")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let workspace = super::load_workspace(&context.app)?;
    let run = workspace
        .swarm_runs
        .iter()
        .filter(|run| run.workspace_configuration_id == workspace_configuration_id)
        .max_by_key(|run| run.created_at)
        .ok_or_else(|| "Launch a ProofSwarm run before requesting a message.".to_string())?;
    if recipient_agent_ids.iter().any(|recipient| {
        !workspace.swarm_agents.iter().any(|agent| {
            agent.swarm_id == run.id && (agent.id == *recipient || agent.handle == *recipient)
        })
    }) {
        return Err("Every recipient must be an agent in the selected ProofSwarm run.".to_string());
    }
    let canonical_recipient_ids = recipient_agent_ids
        .iter()
        .map(|recipient| {
            workspace
                .swarm_agents
                .iter()
                .find(|agent| {
                    agent.swarm_id == run.id
                        && (agent.id == *recipient || agent.handle == *recipient)
                })
                .map(|agent| agent.id.clone())
                .ok_or_else(|| {
                    "Every recipient must be an agent in the selected ProofSwarm run.".to_string()
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let recipient_count = canonical_recipient_ids.len();
    let normalized = json!({
        "workspaceConfigurationId": workspace_configuration_id,
        "recipientAgentIds": canonical_recipient_ids,
        "content": content,
        "urgent": urgent,
    });
    let proposal = enqueue_proposal(
        context,
        "request_swarm_message",
        normalized,
        format!(
            "Send a message to {recipient_count} ProofSwarm agent{} in {}.",
            if recipient_count == 1 { "" } else { "s" },
            bounded_text(&run.name, 100)
        ),
    )?;
    Ok(json!({ "pending": true, "proposal": proposal }))
}

fn propose_navigation(context: &ServerContext, arguments: &Value) -> Result<Value, String> {
    let route = string_arg(arguments, "route")?;
    validate_navigation_target(&context.app, &route, arguments)?;
    let proposal = enqueue_proposal(
        context,
        "request_navigation",
        arguments.clone(),
        format!("Navigate FlagForge AI to the {route} view."),
    )?;
    Ok(json!({ "pending": true, "proposal": proposal }))
}

fn propose_workspace_start(context: &ServerContext, arguments: &Value) -> Result<Value, String> {
    let workspace_configuration_id = string_arg(arguments, "workspaceConfigurationId")?;
    let workspace = super::load_workspace(&context.app)?;
    let configuration = workspace
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == workspace_configuration_id)
        .ok_or_else(|| "That workspace is no longer saved in FlagForge AI.".to_string())?;
    if configuration.product_mode != crate::workspaces::ProductMode::ProofSpace {
        return Err(
            "Only a saved ProofSpace workspace can be started by this proposal.".to_string(),
        );
    }
    let proposal = enqueue_proposal(
        context,
        "request_workspace_start",
        json!({ "workspaceConfigurationId": workspace_configuration_id }),
        format!(
            "Start eligible assigned terminals in the saved ProofSpace workspace {}. Already-running and unassigned terminals are not started.",
            bounded_text(&configuration.name, 100)
        ),
    )?;
    Ok(json!({ "pending": true, "proposal": proposal }))
}

fn propose_proofcheck_scan(context: &ServerContext, arguments: &Value) -> Result<Value, String> {
    let workspace_id = string_arg(arguments, "workspaceId")?;
    let mode = scan_mode_arg(arguments)?;
    let workspace = super::load_workspace(&context.app)?;
    let target = workspace
        .proofcheck_workspaces
        .iter()
        .find(|workspace| workspace.id == workspace_id)
        .ok_or_else(|| "That ProofCheck workspace is no longer saved.".to_string())?;
    let mode_name = match mode {
        crate::proofcheck::scan::ScanMode::Quick => "quick",
        crate::proofcheck::scan::ScanMode::Standard => "standard",
        crate::proofcheck::scan::ScanMode::Full => "full",
    };
    let proposal = enqueue_proposal(
        context,
        "request_proofcheck_scan",
        json!({ "workspaceId": workspace_id, "mode": mode_name }),
        format!(
            "Run a {mode_name} ProofCheck source scan for {}. Project commands and runtime probes are disabled.",
            bounded_text(&target.name, 100)
        ),
    )?;
    Ok(json!({ "pending": true, "proposal": proposal }))
}

fn scan_mode_arg(arguments: &Value) -> Result<crate::proofcheck::scan::ScanMode, String> {
    match string_arg(arguments, "mode")?.as_str() {
        "quick" => Ok(crate::proofcheck::scan::ScanMode::Quick),
        "standard" => Ok(crate::proofcheck::scan::ScanMode::Standard),
        "full" => Ok(crate::proofcheck::scan::ScanMode::Full),
        _ => Err("mode must be quick, standard, or full.".to_string()),
    }
}

fn bounded_text(text: &str, max_chars: usize) -> String {
    let redacted = crate::credentials::redact(text);
    let mut chars = redacted.chars();
    let mut value = chars.by_ref().take(max_chars).collect::<String>();
    if chars.next().is_some() {
        value.push('…');
    }
    value
}

fn string_arg(arguments: &Value, key: &str) -> Result<String, String> {
    arguments
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("{key} must be a string."))
}

fn string_array_arg(arguments: &Value, key: &str) -> Result<Vec<String>, String> {
    arguments
        .get(key)
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .ok_or_else(|| format!("{key} must be an array of strings."))
}

pub(crate) fn tool_definitions() -> Value {
    json!([
        {
            "name": "get_projects_and_workspaces",
            "description": "Read saved projects and workspace configurations together with their current runtime session statuses.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false }
        },
        {
            "name": "get_swarm_status",
            "description": "Read saved ProofSwarm runs, task and agent statuses, and message counts.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false }
        },
        {
            "name": "get_swarm_messages",
            "description": "Read a bounded recent message history for a saved ProofSwarm run.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "swarmId": { "type": "string", "maxLength": 200 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false }
        },
        {
            "name": "get_proofcheck_results",
            "description": "Read bounded saved ProofCheck run results and ProofCheck workspace scan summaries. In-progress or incomplete work remains identified as such.",
            "inputSchema": {
                "type": "object",
                "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 20 } },
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false }
        },
        {
            "name": "request_swarm_message",
            "description": "Submit a ProofSwarm message proposal. The message is not sent until a person approves it in the local FlagForge AI app.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspaceConfigurationId": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "recipientAgentIds": { "type": "array", "items": { "type": "string", "minLength": 1, "maxLength": 200 }, "minItems": 1, "maxItems": 30 },
                    "content": { "type": "string", "minLength": 1, "maxLength": 4000 },
                    "urgent": { "type": "boolean" }
                },
                "required": ["workspaceConfigurationId", "recipientAgentIds", "content"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }
        },
        {
            "name": "request_workspace_start",
            "description": "Request starting the terminals in one saved ProofSpace workspace. The local app must approve the proposal; arbitrary paths and runtimes cannot be supplied.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspaceConfigurationId": { "type": "string", "minLength": 1, "maxLength": 200 }
                },
                "required": ["workspaceConfigurationId"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }
        },
        {
            "name": "request_proofcheck_scan",
            "description": "Request a scan for an existing ProofCheck workspace. The local app must approve; project commands and runtime probes are disabled.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workspaceId": { "type": "string", "minLength": 1, "maxLength": 200 },
                    "mode": { "type": "string", "enum": ["quick", "standard", "full"] }
                },
                "required": ["workspaceId", "mode"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }
        },
        {
            "name": "request_navigation",
            "description": "Submit a local FlagForge AI view navigation proposal. It is delivered to the UI only after local approval.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "route": { "type": "string", "enum": ["dashboard", "proofspace", "proofswarm", "proofcheck", "agent-chat"] },
                    "projectId": { "type": "string", "maxLength": 200 },
                    "workspaceConfigurationId": { "type": "string", "maxLength": 200 }
                },
                "required": ["route"],
                "additionalProperties": false
            },
            "annotations": { "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false }
        }
    ])
}

pub(crate) fn validate_tool_call(name: &str, arguments: &Value) -> Result<(), String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "Tool arguments must be a JSON object.".to_string())?;
    let allowed = match name {
        "get_projects_and_workspaces" | "get_swarm_status" => &[][..],
        "get_swarm_messages" => &["swarmId", "limit"][..],
        "get_proofcheck_results" => &["limit"][..],
        "request_swarm_message" => &[
            "workspaceConfigurationId",
            "recipientAgentIds",
            "content",
            "urgent",
        ][..],
        "request_workspace_start" => &["workspaceConfigurationId"][..],
        "request_proofcheck_scan" => &["workspaceId", "mode"][..],
        "request_navigation" => &["route", "projectId", "workspaceConfigurationId"][..],
        _ => return Err("That MCP tool is not available in FlagForge AI.".to_string()),
    };
    if object.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err("Tool arguments contain an unsupported field.".to_string());
    }
    match name {
        "get_projects_and_workspaces" | "get_swarm_status" => {}
        "get_swarm_messages" => {
            if object.get("swarmId").is_some_and(|value| {
                value
                    .as_str()
                    .map_or(true, |value| value.is_empty() || value.len() > 200)
            }) {
                return Err("swarmId must be a non-empty string of at most 200 bytes.".to_string());
            }
            validate_limit(arguments, 50)?;
        }
        "get_proofcheck_results" => validate_limit(arguments, MAX_PROOF_CHECK_RUNS)?,
        "request_swarm_message" => {
            let workspace_id = object
                .get("workspaceConfigurationId")
                .and_then(Value::as_str)
                .ok_or_else(|| "workspaceConfigurationId must be a string.".to_string())?;
            if workspace_id.trim().is_empty() || workspace_id.len() > 200 {
                return Err("workspaceConfigurationId must contain 1 to 200 bytes.".to_string());
            }
            let recipients = object
                .get("recipientAgentIds")
                .and_then(Value::as_array)
                .ok_or_else(|| "recipientAgentIds must be an array.".to_string())?;
            if recipients.is_empty()
                || recipients.len() > 30
                || recipients.iter().any(|item| {
                    item.as_str()
                        .map_or(true, |value| value.trim().is_empty() || value.len() > 200)
                })
            {
                return Err("Provide between 1 and 30 non-empty recipient agent IDs.".to_string());
            }
            let content = object
                .get("content")
                .and_then(Value::as_str)
                .ok_or_else(|| "content must be a string.".to_string())?;
            if content.trim().is_empty() || content.chars().count() > 4000 {
                return Err("content must contain 1 to 4000 characters.".to_string());
            }
            if object
                .get("urgent")
                .is_some_and(|value| value.as_bool().is_none())
            {
                return Err("urgent must be a boolean.".to_string());
            }
        }
        "request_workspace_start" => {
            let workspace_id = object
                .get("workspaceConfigurationId")
                .and_then(Value::as_str)
                .ok_or_else(|| "workspaceConfigurationId must be a string.".to_string())?;
            if workspace_id.trim().is_empty() || workspace_id.len() > 200 {
                return Err("workspaceConfigurationId must contain 1 to 200 bytes.".to_string());
            }
        }
        "request_proofcheck_scan" => {
            let workspace_id = object
                .get("workspaceId")
                .and_then(Value::as_str)
                .ok_or_else(|| "workspaceId must be a string.".to_string())?;
            if workspace_id.trim().is_empty() || workspace_id.len() > 200 {
                return Err("workspaceId must contain 1 to 200 bytes.".to_string());
            }
            if !matches!(
                object.get("mode").and_then(Value::as_str),
                Some("quick" | "standard" | "full")
            ) {
                return Err("mode must be quick, standard, or full.".to_string());
            }
        }
        "request_navigation" => {
            let route = object
                .get("route")
                .and_then(Value::as_str)
                .ok_or_else(|| "route must be a string.".to_string())?;
            if !matches!(
                route,
                "dashboard" | "proofspace" | "proofswarm" | "proofcheck" | "agent-chat"
            ) {
                return Err("route must be a supported local FlagForge AI view.".to_string());
            }
            for key in ["projectId", "workspaceConfigurationId"] {
                if object.get(key).is_some_and(|value| {
                    value
                        .as_str()
                        .map_or(true, |value| value.is_empty() || value.len() > 200)
                }) {
                    return Err(format!("{key} must be a string of at most 200 bytes."));
                }
            }
        }
        _ => return Err("That MCP tool is not available in FlagForge AI.".to_string()),
    }
    Ok(())
}

fn validate_limit(arguments: &Value, maximum: usize) -> Result<(), String> {
    if let Some(value) = arguments.get("limit") {
        let Some(limit) = value.as_u64() else {
            return Err("limit must be an integer.".to_string());
        };
        if limit == 0 || limit > maximum as u64 {
            return Err(format!("limit must be between 1 and {maximum}."));
        }
    }
    Ok(())
}

fn serve(listener: TcpListener, context: Arc<ServerContext>) {
    while !context.stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _)) => handle_connection(&mut stream, &context),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(15))
            }
            Err(_) => break,
        }
    }
    context.running.store(false, Ordering::Release);
}

#[derive(Debug)]
struct HttpRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> io::Result<HttpRequest> {
    let deadline = Instant::now() + Duration::from_secs(5);
    stream.set_write_timeout(Some(SOCKET_TIMEOUT))?;
    let mut received = Vec::with_capacity(4096);
    let separator = b"\r\n\r\n";
    let header_end = loop {
        let mut chunk = [0u8; 2048];
        let count = read_with_deadline(stream, &mut chunk, deadline)?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "closed before headers",
            ));
        }
        received.extend_from_slice(&chunk[..count]);
        if let Some(position) = find_subslice(&received, separator) {
            if position > MAX_HEADER_BYTES {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "headers too large",
                ));
            }
            break position;
        }
        if received.len() > MAX_HEADER_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "headers too large",
            ));
        }
    };
    let header_text = std::str::from_utf8(&received[..header_end])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid headers"))?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing request line"))?;
    let mut request_parts = request_line.split_ascii_whitespace();
    let method = request_parts.next().unwrap_or_default().to_string();
    let target = request_parts.next().unwrap_or_default().to_string();
    let version = request_parts.next().unwrap_or_default();
    if request_parts.next().is_some()
        || !matches!(version, "HTTP/1.0" | "HTTP/1.1")
        || method.is_empty()
        || target.is_empty()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid request line",
        ));
    }
    let mut headers = HashMap::new();
    for line in lines {
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid header"))?;
        if name.is_empty()
            || name
                .bytes()
                .any(|byte| !byte.is_ascii_alphanumeric() && byte != b'-')
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid header name",
            ));
        }
        let name = name.to_ascii_lowercase();
        if headers.insert(name, value.trim().to_string()).is_some() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "duplicate header",
            ));
        }
    }
    if headers.contains_key("transfer-encoding") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "transfer encoding is not supported",
        ));
    }
    let body_length = match headers.get("content-length") {
        Some(value) => parse_body_length(value)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid content length"))?,
        None if method == "POST" => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing content length",
            ))
        }
        None => 0,
    };
    let body_start = header_end + separator.len();
    let already_read = received.len().saturating_sub(body_start);
    if already_read > body_length {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "body exceeds declared length",
        ));
    }
    let mut body = received[body_start..].to_vec();
    body.reserve(body_length.saturating_sub(body.len()));
    while body.len() < body_length {
        let remaining = body_length - body.len();
        let mut chunk = vec![0u8; remaining.min(8192)];
        let count = read_with_deadline(stream, &mut chunk, deadline)?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "closed before body",
            ));
        }
        body.extend_from_slice(&chunk[..count]);
    }
    Ok(HttpRequest {
        method,
        target,
        headers,
        body,
    })
}

fn read_with_deadline(
    stream: &mut TcpStream,
    buffer: &mut [u8],
    deadline: Instant,
) -> io::Result<usize> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "request timed out"));
    }
    stream.set_read_timeout(Some(remaining.min(SOCKET_TIMEOUT)))?;
    stream.read(buffer)
}

fn parse_body_length(raw: &str) -> Result<usize, ()> {
    let length = raw.parse::<usize>().map_err(|_| ())?;
    if length > MAX_BODY_BYTES {
        return Err(());
    }
    Ok(length)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn handle_connection(stream: &mut TcpStream, context: &ServerContext) {
    let request = match read_http_request(stream) {
        Ok(request) => request,
        Err(error) => {
            if error.kind() == io::ErrorKind::TimedOut {
                write_empty_response(stream, 408, "Request Timeout", None);
            } else {
                write_empty_response(stream, 400, "Bad Request", None);
            }
            return;
        }
    };
    let host = request
        .headers
        .get("host")
        .map(String::as_str)
        .unwrap_or_default();
    if !valid_host_header(host, &context.endpoint) {
        write_empty_response(stream, 403, "Forbidden", None);
        return;
    }
    if request
        .headers
        .get("origin")
        .is_some_and(|origin| !is_loopback_origin(origin))
    {
        write_empty_response(stream, 403, "Forbidden", None);
        return;
    }
    if request.method != "POST" || request.target != MCP_ENDPOINT_PATH {
        write_empty_response(stream, 405, "Method Not Allowed", None);
        return;
    }
    if !authorization_matches(request.headers.get("authorization"), &context.token) {
        write_empty_response(
            stream,
            401,
            "Unauthorized",
            Some("WWW-Authenticate: Bearer\r\n"),
        );
        return;
    }
    if !request
        .headers
        .get("content-type")
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("application/json"))
    {
        write_empty_response(stream, 415, "Unsupported Media Type", None);
        return;
    }
    if !request.headers.get("accept").is_some_and(|value| {
        let lowered = value.to_ascii_lowercase();
        lowered.contains("application/json") && lowered.contains("text/event-stream")
    }) {
        write_empty_response(stream, 406, "Not Acceptable", None);
        return;
    }

    let rpc: Value = match serde_json::from_slice(&request.body) {
        Ok(value) => value,
        Err(_) => {
            let body = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } });
            write_json_response(stream, 400, "Bad Request", &body, true);
            return;
        }
    };
    if let Err(message) = validate_rpc_envelope(&rpc) {
        let id = rpc
            .get("id")
            .filter(|value| valid_request_id(value))
            .cloned()
            .unwrap_or(Value::Null);
        let body = rpc_error(id, -32600, message);
        write_json_response(stream, 400, "Bad Request", &body, true);
        return;
    }
    let method = rpc
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !validate_protocol_header(
        method,
        request
            .headers
            .get("mcp-protocol-version")
            .map(String::as_str),
    ) {
        let body = rpc_error(
            rpc.get("id").cloned().unwrap_or(Value::Null),
            -32600,
            "Missing or unsupported MCP-Protocol-Version header",
        );
        write_json_response(stream, 400, "Bad Request", &body, true);
        return;
    }
    match handle_rpc(context, rpc) {
        Some(body) => write_json_response(stream, 200, "OK", &body, true),
        None => write_empty_response(
            stream,
            202,
            "Accepted",
            Some(&format!("MCP-Protocol-Version: {MCP_PROTOCOL_VERSION}\r\n")),
        ),
    }
}

fn write_empty_response(stream: &mut TcpStream, status: u16, reason: &str, extra: Option<&str>) {
    let extra = extra.unwrap_or_default();
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(response.as_bytes());
}

fn write_json_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    value: &Value,
    protocol_header: bool,
) {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    if body.len() > MAX_RESPONSE_BYTES {
        write_empty_response(stream, 500, "Internal Server Error", None);
        return;
    }
    let protocol_header = if protocol_header {
        format!("MCP-Protocol-Version: {MCP_PROTOCOL_VERSION}\r\n")
    } else {
        String::new()
    };
    let headers = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\n{protocol_header}Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream
        .write_all(headers.as_bytes())
        .and_then(|_| stream.write_all(&body));
}

fn handle_rpc(context: &ServerContext, request: Value) -> Option<Value> {
    let Some(object) = request.as_object() else {
        return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
    };
    let id = object.get("id").cloned();
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let is_notification = id.is_none();
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || method.is_empty() {
        return (!is_notification)
            .then(|| rpc_error(id.unwrap_or(Value::Null), -32600, "Invalid Request"));
    }
    if is_notification {
        return None;
    }
    let id = id.unwrap_or(Value::Null);
    let params = object.get("params").cloned().unwrap_or_else(|| json!({}));
    let response = match method {
        "initialize" => initialize_response(&id, &params),
        "notifications/initialized" => return None,
        "notifications/cancelled" => return None,
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": tool_definitions() }
        }),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match call_tool(context, name, &arguments) {
                Ok(payload) => {
                    json!({ "jsonrpc": "2.0", "id": id, "result": tool_result(payload, false) })
                }
                Err(error) => {
                    json!({ "jsonrpc": "2.0", "id": id, "result": tool_result(json!({ "error": error }), true) })
                }
            }
        }
        _ => rpc_error(id, -32601, "Method not found"),
    };
    Some(response)
}

fn validate_rpc_envelope(request: &Value) -> Result<(), &'static str> {
    let Some(object) = request.as_object() else {
        return Err("JSON-RPC request must be an object");
    };
    if object.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err("JSON-RPC version must be 2.0");
    }
    let Some(method) = object.get("method").and_then(Value::as_str) else {
        return Err("JSON-RPC method must be a string");
    };
    if method.is_empty() {
        return Err("JSON-RPC method cannot be empty");
    }
    if object
        .get("params")
        .is_some_and(|params| !params.is_object())
    {
        return Err("MCP params must be an object");
    }
    let has_id = object.contains_key("id");
    if has_id && !object.get("id").is_some_and(valid_request_id) {
        return Err("JSON-RPC id must be a string or integer");
    }
    if method.starts_with("notifications/") {
        if has_id {
            return Err("Notifications must not include an id");
        }
        if !matches!(
            method,
            "notifications/initialized" | "notifications/cancelled"
        ) {
            return Err("Unsupported notification");
        }
        if method == "notifications/cancelled" {
            let params = object
                .get("params")
                .ok_or("Cancellation notification requires params")?;
            if !params.get("requestId").is_some_and(valid_request_id) {
                return Err("Cancellation notification requires a valid requestId");
            }
        }
    } else if !has_id {
        return Err("JSON-RPC requests must include an id");
    }
    Ok(())
}

fn valid_request_id(value: &Value) -> bool {
    value.as_str().is_some() || value.as_i64().is_some() || value.as_u64().is_some()
}

fn initialize_response(id: &Value, params: &Value) -> Value {
    if !params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .is_some_and(|version| !version.is_empty())
    {
        return rpc_error(id.clone(), -32602, "initialize requires protocolVersion");
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "proofstack", "version": env!("CARGO_PKG_VERSION") },
            "instructions": "FlagForge AI exposes saved local project, workspace, ProofSwarm, and ProofCheck state. Any requested action is a proposal that requires local approval."
        }
    })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_result(mut payload: Value, mut is_error: bool) -> Value {
    let serialized = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    if serialized.len() > MAX_RESPONSE_BYTES / 4 {
        payload = json!({ "error": "Tool output exceeded the local response limit." });
        is_error = true;
    }
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_string());
    json!({ "content": [{ "type": "text", "text": text }], "structuredContent": payload, "isError": is_error })
}

fn valid_host_header(host: &str, endpoint: &str) -> bool {
    let Some(port) = endpoint
        .strip_prefix("http://127.0.0.1:")
        .and_then(|value| value.split('/').next())
    else {
        return false;
    };
    let Some((hostname, host_port)) = host.rsplit_once(':') else {
        return false;
    };
    host_port == port
        && matches!(
            hostname.to_ascii_lowercase().as_str(),
            "127.0.0.1" | "localhost"
        )
}

fn is_loopback_origin(origin: &str) -> bool {
    if origin == "tauri://localhost" {
        return true;
    }
    let Some((scheme, authority)) = origin.split_once("://") else {
        return false;
    };
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        || authority.is_empty()
        || authority.contains('/')
        || authority.contains('?')
        || authority.contains('#')
        || authority.contains('@')
    {
        return false;
    }
    let (host, port) = if authority.starts_with('[') {
        let Some((host, suffix)) = authority.split_once(']') else {
            return false;
        };
        let port = if suffix.is_empty() {
            None
        } else if let Some(raw_port) = suffix.strip_prefix(':') {
            Some(raw_port)
        } else {
            return false;
        };
        (format!("{}]", host.to_ascii_lowercase()), port)
    } else {
        let mut parts = authority.split(':');
        let host = parts.next().unwrap_or_default().to_ascii_lowercase();
        let port = parts.next();
        if parts.next().is_some() {
            return false;
        }
        (host, port)
    };
    let host_is_loopback = matches!(
        host.as_str(),
        "localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost"
    );
    host_is_loopback
        && port.map_or(true, |port| {
            port.parse::<u16>().map_or(false, |number| number > 0)
        })
}

fn authorization_matches(header: Option<&String>, expected: &str) -> bool {
    let Some(header) = header else {
        return false;
    };
    let Some((scheme, provided)) = header.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("Bearer")
        || provided.is_empty()
        || provided.bytes().any(|byte| byte.is_ascii_whitespace())
    {
        return false;
    }
    constant_time_eq(provided.as_bytes(), expected.as_bytes())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

pub(crate) fn validate_protocol_header(method: &str, version: Option<&str>) -> bool {
    method == "initialize" || version == Some(MCP_PROTOCOL_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_and_host_checks_only_accept_loopback_authorities() {
        assert!(is_loopback_origin("http://localhost:1421"));
        assert!(is_loopback_origin("https://127.0.0.1:3000"));
        assert!(is_loopback_origin("http://[::1]:8080"));
        assert!(is_loopback_origin("tauri://localhost"));
        assert!(!is_loopback_origin("https://localhost.attacker.example"));
        assert!(!is_loopback_origin("https://example.test"));
        assert!(!is_loopback_origin("http://localhost.evil"));
        assert!(!is_loopback_origin("http://localhost:bad"));
        assert!(!is_loopback_origin("http://[::1]attacker:80"));
        assert!(valid_host_header(
            "127.0.0.1:4567",
            "http://127.0.0.1:4567/mcp"
        ));
        assert!(valid_host_header(
            "localhost:4567",
            "http://127.0.0.1:4567/mcp"
        ));
        assert!(!valid_host_header(
            "127.0.0.1:4568",
            "http://127.0.0.1:4567/mcp"
        ));
        assert!(!valid_host_header(
            "evil.example:4567",
            "http://127.0.0.1:4567/mcp"
        ));
    }

    #[test]
    fn bearer_scheme_is_case_insensitive_and_token_is_compared_exactly() {
        let token = "a".repeat(64);
        assert!(authorization_matches(
            Some(&format!("Bearer {token}")),
            &token
        ));
        assert!(authorization_matches(
            Some(&format!("bearer {token}")),
            &token
        ));
        assert!(authorization_matches(
            Some(&format!("BEARER {token}")),
            &token
        ));
        assert!(!authorization_matches(None, &token));
        assert!(!authorization_matches(
            Some(&format!("Bearer {token} extra")),
            &token
        ));
        let wrong = "Bearer wrong".to_string();
        assert!(!authorization_matches(Some(&wrong), &token));
    }

    #[test]
    fn initialize_omits_protocol_header_but_followup_requests_require_it() {
        assert!(validate_protocol_header("initialize", None));
        assert!(validate_protocol_header(
            "tools/list",
            Some(MCP_PROTOCOL_VERSION)
        ));
        assert!(!validate_protocol_header("tools/list", None));
        assert!(!validate_protocol_header("tools/call", Some("2024-11-05")));
    }

    #[test]
    fn rpc_envelope_rejects_malformed_requests_and_notifications() {
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": MCP_PROTOCOL_VERSION }
        }))
        .is_ok());
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "method": "tools/list"
        }))
        .is_err());
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "notifications/initialized"
        }))
        .is_err());
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/unknown"
        }))
        .is_err());
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "id": 1.5,
            "method": "tools/list"
        }))
        .is_err());
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": []
        }))
        .is_err());
        assert!(validate_rpc_envelope(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }))
        .is_ok());
    }

    #[test]
    fn request_size_and_tool_arguments_are_bounded() {
        assert!(parse_body_length("1024").is_ok());
        assert!(parse_body_length(&(MAX_BODY_BYTES + 1).to_string()).is_err());
        assert!(validate_tool_call("get_projects_and_workspaces", &json!({})).is_ok());
        assert!(
            validate_tool_call("get_projects_and_workspaces", &json!({ "path": "/tmp" })).is_err()
        );
        assert!(validate_tool_call("get_swarm_messages", &json!({ "limit": 51 })).is_err());
        assert!(validate_tool_call(
            "request_swarm_message",
            &json!({
                "workspaceConfigurationId": "wsc_1",
                "recipientAgentIds": ["agent_1"],
                "content": "ok"
            })
        )
        .is_ok());
        assert!(validate_tool_call(
            "request_swarm_message",
            &json!({
                "workspaceConfigurationId": "wsc_1",
                "recipientAgentIds": [],
                "content": "ok"
            })
        )
        .is_err());
        assert!(validate_tool_call(
            "request_navigation",
            &json!({ "route": "https://example.test" })
        )
        .is_err());
        assert!(validate_tool_call(
            "request_workspace_start",
            &json!({ "workspaceConfigurationId": "wsc_1" })
        )
        .is_ok());
        assert!(validate_tool_call(
            "request_workspace_start",
            &json!({ "workspaceConfigurationId": "wsc_1", "cwd": "/tmp" })
        )
        .is_err());
        assert!(validate_tool_call(
            "request_proofcheck_scan",
            &json!({ "workspaceId": "pcw_1", "mode": "standard" })
        )
        .is_ok());
        assert!(validate_tool_call(
            "request_proofcheck_scan",
            &json!({ "workspaceId": "pcw_1", "mode": "runtime" })
        )
        .is_err());
    }

    #[test]
    fn read_tools_advertise_read_only_annotations() {
        let tools = tool_definitions();
        for name in [
            "get_projects_and_workspaces",
            "get_swarm_status",
            "get_swarm_messages",
            "get_proofcheck_results",
        ] {
            let tool = tools
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["name"] == name)
                .unwrap();
            assert_eq!(tool["annotations"]["readOnlyHint"], true);
        }
    }
}
