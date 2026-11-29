mod accounts;
mod agent_activity;
mod agent_chat;
mod agent_models;
mod agents;
/// The account session: sign-in through the site, plan checks, billing hand-off.
mod auth;
mod automations;
mod brain;
mod browser;
/// The squad cascade driven end to end against the real parser and bus.
#[cfg(test)]
mod cascade_tests;
mod catalog;
mod classify;
mod computer_use;
mod context;
mod conversation;
mod credentials;
mod detect;
mod excerpt;
mod execute;
mod file_access;
mod files;
mod git;
mod limits;
#[cfg(all(feature = "live-dev", target_os = "macos"))]
mod live_dev;
mod manager;
mod mcp_oauth;
mod models;
mod oauth;
/// The ProofStack-owned OAuth lifecycle: pending flows, loopback callback,
/// token exchange into the OS secure credential store, refresh.
mod oauth_session;
mod opencode;
mod plan;
mod planner;
mod plugins;
mod preamble;
mod process;
mod proofcheck;
mod proofstack_mcp;
mod proofstack_mcp_planner;
mod release_guard;
mod flagsmith_lab;
mod providers;
mod records;
mod refine;
pub mod remote;
mod resources;
mod runtime;
mod session;
mod simulator_manager;
mod skills;
mod stack;
mod store;
mod swarm;
mod task;
#[cfg(test)]
mod testutil;
mod timing;
mod token_activity;
mod tools;
mod usage;
mod verify;
mod workspaces;
mod worktrees;

use catalog::ModelCatalog;
use context::ProjectContext;
use credentials::{CredentialStatus, CredentialStore, MacOsKeychainCredentialStore};
use limits::ContextLimits;
use providers::ProviderRegistry;
use records::{AgentEventRecord, AgentRunRecord, ProjectDetection, ProjectRecord};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use task::{ProjectTaskState, TaskRequest, TaskStatus};
use tauri::{AppHandle, Emitter, Manager};
#[cfg(not(target_os = "macos"))]
use tauri_plugin_opener::OpenerExt;

#[cfg(test)]
mod proofcheck_regression_tests;

// The account commands live in `auth`, but the handler names them flat, the
// same way every command in this file is named.
use auth::{
    auth_open_checkout, auth_open_reset, auth_open_sign_in, auth_open_sign_up, auth_refresh,
    auth_session, auth_sign_in, auth_sign_out,
};

/// All credential reads stay behind this boundary. macOS uses an encrypted
/// Application Support vault, Windows uses Credential Manager, and
/// unsupported platforms report unavailable without ever writing plain text.
fn credential_store() -> impl CredentialStore {
    MacOsKeychainCredentialStore
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenedProject {
    project: ProjectRecord,
    projects: Vec<ProjectRecord>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenedWorkspace {
    configuration: workspaces::WorkspaceConfiguration,
    project: ProjectRecord,
}

/// FlagForge AI's own data folder. Nothing is ever written into a user project.
fn app_data_file<R: tauri::Runtime>(app: &AppHandle<R>, name: &str) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Could not resolve the FlagForge AI data folder: {e}"))?;
    Ok(dir.join(name))
}

fn workspace_file<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app_data_file(app, "workspace.json")
}

/// The pre-workspace store. Read once, for migration, and never written again.
fn legacy_task_state_file<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app_data_file(app, "task-state.json")
}

/// The pre-workspace project list. Read once, for migration, never written.
fn legacy_recent_projects_file<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app_data_file(app, "recent-projects.json")
}

#[tauri::command]
async fn remote_access_enable(
    app: AppHandle,
    relay_url: Option<String>,
    direct_port: Option<u16>,
) -> Result<remote::supervisor::RemoteAccessSnapshot, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "FlagForge AI data folder is unavailable.".to_string())?;
    let config_root = root.clone();
    tauri::async_runtime::spawn_blocking(move || {
        remote::relay_client::enable(&config_root, relay_url, direct_port)
    })
    .await
    .map_err(|_| "Remote access could not be enabled.".to_string())??;

    let supabase_access_token = app.state::<auth::AuthState>().access_token();
    let sessions = session_manager(&app);
    let events = app
        .state::<std::sync::Arc<remote::events::EventHub>>()
        .inner()
        .clone();
    let api = std::sync::Arc::new(remote::RemoteApi::new(root.clone(), sessions, events));
    let controller = app.state::<remote::supervisor::RemoteAccessController>();
    controller
        .start(root.clone(), api, supabase_access_token, app.clone())
        .await?;
    controller.snapshot(&root)
}

#[tauri::command]
async fn remote_access_disable(
    app: AppHandle,
) -> Result<remote::supervisor::RemoteAccessSnapshot, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "FlagForge AI data folder is unavailable.".to_string())?;
    remote::relay_client::disable(&root)?;
    let controller = app.state::<remote::supervisor::RemoteAccessController>();
    controller.shutdown().await;
    controller.snapshot(&root)
}

#[tauri::command]
fn remote_access_status(
    app: AppHandle,
) -> Result<remote::supervisor::RemoteAccessSnapshot, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "FlagForge AI data folder is unavailable.".to_string())?;
    app.state::<remote::supervisor::RemoteAccessController>()
        .snapshot(&root)
}

/// Rebinds the relay to the current in-memory Supabase access token after
/// sign-in or refresh. The relay never reads the token from disk and its
/// connection is replaced before the old token can be retried again.
///
/// The paywall polls this every few seconds for a free plan and normally gets
/// the same token back, so `start` keeps an already-live socket untouched when
/// nothing about the binding changed. Replacing it anyway dropped Desktop out
/// of the DeviceRoom on every poll, which the phone showed as Online ↔
/// Offline flapping.
pub(crate) fn restart_remote_relay(app: &AppHandle) -> Result<(), String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "FlagForge AI data folder is unavailable.".to_string())?;
    let sessions = session_manager(app);
    let events = app
        .state::<std::sync::Arc<remote::events::EventHub>>()
        .inner()
        .clone();
    let api = std::sync::Arc::new(remote::RemoteApi::new(root.clone(), sessions, events));
    let token = app.state::<auth::AuthState>().access_token();
    app.state::<remote::supervisor::RemoteAccessController>()
        .restart_relay(root, api, token, app.clone())
}

#[tauri::command]
async fn remote_access_create_pairing(
    app: AppHandle,
) -> Result<remote::protocol::PairingCredentialPayload, String> {
    app.state::<remote::supervisor::RemoteAccessController>()
        .create_relay_pairing()
        .await
}

#[tauri::command]
fn remote_access_create_direct_pairing(
    app: AppHandle,
    name: Option<String>,
) -> Result<remote::supervisor::DirectPairingSeed, String> {
    app.state::<remote::supervisor::RemoteAccessController>()
        .issue_direct_pairing(name)
}

#[tauri::command]
async fn remote_access_create_pairing_v2(
    app: AppHandle,
    client_name: Option<String>,
    desktop_name: Option<String>,
) -> Result<remote::supervisor::RemotePairingOfferV2, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "FlagForge AI data folder is unavailable.".to_string())?;
    app.state::<remote::supervisor::RemoteAccessController>()
        .create_pairing_offer_v2(&root, client_name, desktop_name)
        .await
}

#[tauri::command]
async fn remote_access_revoke_direct_device(
    app: AppHandle,
    device_id: String,
) -> Result<remote::supervisor::DirectDeviceRevokeResult, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|_| "FlagForge AI data folder is unavailable.".to_string())?;
    app.state::<remote::supervisor::RemoteAccessController>()
        .revoke_direct_device(&root, &device_id)
        .await
}

/// Loads the workspace and, when loading migrated it, backs the original up and
/// writes the migrated copy atomically before anything else touches it.
fn load_workspace<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<records::Workspace, String> {
    let task_state = legacy_task_state_file(app)?;
    let recent_projects = legacy_recent_projects_file(app)?;
    let file = workspace_file(app)?;

    let mut workspace = records::load(
        &file,
        records::LegacyFiles {
            task_state: &task_state,
            recent_projects: &recent_projects,
        },
    );

    if workspaces::migrate_saved_configurations(&mut workspace) {
        workspace.migrated = true;
    }

    if let Err(error) = records::persist_migration(&file, &mut workspace) {
        // The migrated copy could not be written. The original is untouched, so
        // keep serving the recovered data in memory and say what happened.
        workspace.migration_warnings.push(format!(
            "The migrated workspace could not be saved: {error}"
        ));
    }

    Ok(workspace)
}

/// Load, mutate and persist in one place so no command forgets to save.
/// Serialises the whole read-modify-write of the workspace file.
///
/// Every command loads the workspace, changes its own copy and writes it back.
/// Nothing held that window, and `advance_swarm` holds it for seconds at a time
/// while it types into panes — so an operator pressing Send during a launch had
/// their message written into a copy that the advance pass then overwrote. The
/// message was gone, and the composer had already reported it sent.
/// Serialises whole-squad lifecycle operations against each other: launching,
/// restarting one agent's pane, and deleting the workspace they belong to.
///
/// Capacity admission and multi-pane startup are one launch operation — a
/// second swarm waits here rather than consuming some of the first one's five
/// slots between its preflight and its final pane. Deletion joins them because
/// it reads which processes a workspace owns and then forgets the workspace:
/// a launch or restart landing in that window leaves a live PTY that no record
/// owns and nothing will ever stop.
///
/// Always taken *before* `WORKSPACE_WRITE`, never after.
static SWARM_LIFECYCLE: Mutex<()> = Mutex::new(());

thread_local! {
    /// Whether this thread is already inside the critical section. A nested
    /// call must not take the lock again — it is already exclusive, and taking
    /// a plain mutex twice on one thread deadlocks the app.
    static INSIDE_WORKSPACE: Cell<bool> = const { Cell::new(false) };
}

/// Clears the re-entrancy flag however the transaction leaves — including the
/// `?` early returns, which are the common case.
struct InsideWorkspace;

impl Drop for InsideWorkspace {
    fn drop(&mut self) {
        INSIDE_WORKSPACE.with(|inside| inside.set(false));
    }
}

fn with_workspace<T, R: tauri::Runtime>(
    app: &AppHandle<R>,
    action: impl FnOnce(&mut records::Workspace) -> Result<T, String>,
) -> Result<T, String> {
    if INSIDE_WORKSPACE.with(Cell::get) {
        return workspace_transaction(app, action);
    }
    // A poisoned lock means another command panicked mid-transaction. The file
    // it was writing is unchanged — `records::save` is the last step — so the
    // right move is to carry on rather than refuse every write from here on.
    let _lock = remote::api::workspace_write_lock();
    INSIDE_WORKSPACE.with(|inside| inside.set(true));
    let _reset = InsideWorkspace;
    workspace_transaction(app, action)
}

fn workspace_transaction<T, R: tauri::Runtime>(
    app: &AppHandle<R>,
    action: impl FnOnce(&mut records::Workspace) -> Result<T, String>,
) -> Result<T, String> {
    let mut workspace = load_workspace(app)?;
    if workspace.read_only {
        // Refuse rather than write a blank workspace over a file we could not
        // read: whatever it holds is worth more than this change.
        return Err(workspace
            .migration_warnings
            .first()
            .cloned()
            .unwrap_or_else(|| "The stored workspace could not be read.".to_string()));
    }

    let outcome = action(&mut workspace)?;
    // Every write goes through here, which is the only place a retention policy
    // cannot be forgotten by the next command that appends a message.
    swarm::prune_message_history(&mut workspace.swarm_messages);
    records::save(&workspace_file(app)?, &workspace)?;
    Ok(outcome)
}

/// A write transaction whose caller knows whether it changed anything.
///
/// The swarm heartbeat is the only high-frequency maybe-write path. Making its
/// dirty bit explicit avoids cloning or serializing the entire append-only
/// workspace merely to discover that a poll was a no-op.
fn with_workspace_if_changed<T>(
    app: &AppHandle,
    action: impl FnOnce(&mut records::Workspace) -> Result<(T, bool), String>,
) -> Result<T, String> {
    if INSIDE_WORKSPACE.with(Cell::get) {
        return workspace_transaction_if_changed(app, action);
    }
    let _lock = remote::api::workspace_write_lock();
    INSIDE_WORKSPACE.with(|inside| inside.set(true));
    let _reset = InsideWorkspace;
    workspace_transaction_if_changed(app, action)
}

fn workspace_transaction_if_changed<T>(
    app: &AppHandle,
    action: impl FnOnce(&mut records::Workspace) -> Result<(T, bool), String>,
) -> Result<T, String> {
    let mut workspace = load_workspace(app)?;
    if workspace.read_only {
        return Err(workspace
            .migration_warnings
            .first()
            .cloned()
            .unwrap_or_else(|| "The stored workspace could not be read.".to_string()));
    }
    let (outcome, changed) = action(&mut workspace)?;
    // Pruning is itself a change worth persisting: this is the path the swarm
    // heartbeat writes through, and it is the one that appends messages fast
    // enough to reach the cap.
    let pruned = swarm::prune_message_history(&mut workspace.swarm_messages);
    if changed || pruned {
        records::save(&workspace_file(app)?, &workspace)?;
    }
    Ok(outcome)
}

/// Everything crossing the boundary from the renderer is untrusted: only an
/// absolute path that resolves to a readable directory gets through, and it is
/// canonicalized before anything else looks at it.
fn validate_project_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("No folder was selected.".to_string());
    }

    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err("A project path must be absolute.".to_string());
    }

    let canonical = fs::canonicalize(path)
        .map_err(|_| "That folder no longer exists or cannot be reached.".to_string())?;

    if !canonical.is_dir() {
        return Err("That path is not a folder.".to_string());
    }

    fs::read_dir(&canonical)
        .map_err(|_| "FlagForge AI does not have permission to read that folder.".to_string())?;

    Ok(canonical)
}

fn project_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// Reads only from the workspace: the legacy list is migrated on load.
#[tauri::command]
fn list_projects(app: AppHandle) -> Result<Vec<ProjectRecord>, String> {
    let mut projects = load_workspace(&app)?.projects;
    projects.sort_by_key(|project| std::cmp::Reverse(project.last_opened_at));
    Ok(projects)
}

/// Migration warnings the UI should show, if any legacy file was unreadable.
#[tauri::command]
fn workspace_warnings(app: AppHandle) -> Result<Vec<String>, String> {
    Ok(load_workspace(&app)?.migration_warnings)
}

#[tauri::command]
fn sync_agent_profiles(
    app: AppHandle,
    profiles: Vec<records::AgentProfileRecord>,
) -> Result<(), String> {
    agent_chat::validate_agent_profiles(&profiles)?;
    with_workspace(&app, |workspace| {
        workspace.agent_profiles = profiles;
        Ok(())
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RendererAgentConversationSummary {
    id: String,
    chat_key: String,
    agent_id: Option<String>,
    provider_id: String,
    model_id: Option<String>,
    effort: Option<String>,
    provider_session_id: Option<String>,
    status: String,
    title: String,
    message_count: usize,
    created_at: u64,
    updated_at: u64,
}

fn serialized_enum_name(value: impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Rust is the conversation sidebar authority. `chat_key` is only the safe
/// provider-event routing key; `id` is the canonical identity used by clients.
#[tauri::command]
fn list_agent_conversations(
    app: AppHandle,
) -> Result<Vec<RendererAgentConversationSummary>, String> {
    let mut workspace = load_workspace(&app)?;
    let stale_running_chat_keys: std::collections::HashSet<_> = workspace
        .agent_conversations
        .iter()
        .filter(|conversation| {
            conversation.status == records::AgentConversationStatus::Running
                && !agent_chat::turn_is_active(&conversation.frontend_chat_key)
        })
        .map(|conversation| conversation.frontend_chat_key.clone())
        .collect();
    if !stale_running_chat_keys.is_empty() {
        let reconciled = with_workspace(&app, |workspace| {
            let now = store::now_millis();
            let mut changed = false;
            for conversation in &mut workspace.agent_conversations {
                if stale_running_chat_keys.contains(&conversation.frontend_chat_key)
                    && conversation.status == records::AgentConversationStatus::Running
                    && !agent_chat::turn_is_active(&conversation.frontend_chat_key)
                {
                    conversation.status = records::AgentConversationStatus::Failed;
                    conversation.last_error =
                        Some("The Agent turn ended before its final status was saved.".to_string());
                    conversation.updated_at = now;
                    changed = true;
                }
            }
            Ok(changed)
        })?;
        if reconciled {
            workspace = load_workspace(&app)?;
        }
    }
    let mut conversations: Vec<_> = workspace.agent_conversations.iter().collect();
    conversations.sort_by(|left, right| {
        right
            .updated_at
            .cmp(&left.updated_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(conversations
        .into_iter()
        .take(400)
        .map(|conversation| {
            let messages = workspace
                .agent_conversation_messages
                .iter()
                .filter(|message| message.conversation_id == conversation.id);
            let message_count = messages.clone().count();
            let title = conversation.title.clone().unwrap_or_else(|| {
                messages
                    .filter(|message| message.role == records::AgentConversationMessageRole::User)
                    .map(|message| agent_chat::conversation_title(&message.content))
                    .next()
                    .unwrap_or_else(|| "New conversation".to_string())
            });
            RendererAgentConversationSummary {
                id: conversation.id.clone(),
                chat_key: conversation.frontend_chat_key.clone(),
                agent_id: conversation.agent_id.clone(),
                provider_id: conversation.provider_id.clone(),
                model_id: conversation.model_id.clone(),
                effort: conversation.effort.clone(),
                provider_session_id: conversation.provider_session_id.clone(),
                status: serialized_enum_name(conversation.status),
                title,
                message_count,
                created_at: conversation.created_at,
                updated_at: conversation.updated_at,
            }
        })
        .collect())
}

#[tauri::command]
fn agent_conversation_history(
    app: AppHandle,
    conversation_id: String,
) -> Result<remote::types::Conversation, String> {
    let workspace = load_workspace(&app)?;
    let conversation = workspace
        .agent_conversations
        .iter()
        .find(|conversation| conversation.id == conversation_id)
        .ok_or_else(|| "That Agent conversation no longer exists.".to_string())?;
    Ok(remote::api::conversation_dto(&workspace, conversation))
}

#[tauri::command]
fn delete_agent_conversation(app: AppHandle, conversation_id: String) -> Result<bool, String> {
    with_workspace(&app, |workspace| {
        let Some(conversation) = workspace
            .agent_conversations
            .iter()
            .find(|conversation| conversation.id == conversation_id)
        else {
            return Ok(false);
        };
        if conversation.status == records::AgentConversationStatus::Running
            && agent_chat::turn_is_active(&conversation.frontend_chat_key)
        {
            return Err(
                "Stop the active Agent turn before deleting this conversation.".to_string(),
            );
        }
        workspace
            .agent_conversations
            .retain(|conversation| conversation.id != conversation_id);
        workspace
            .agent_conversation_messages
            .retain(|message| message.conversation_id != conversation_id);
        Ok(true)
    })
}

#[tauri::command]
fn delete_agent_conversations_for_agent(app: AppHandle, agent_id: String) -> Result<usize, String> {
    with_workspace(&app, |workspace| {
        let ids: std::collections::HashSet<_> = workspace
            .agent_conversations
            .iter()
            .filter(|conversation| conversation.agent_id.as_deref() == Some(agent_id.as_str()))
            .map(|conversation| conversation.id.clone())
            .collect();
        if workspace.agent_conversations.iter().any(|conversation| {
            ids.contains(&conversation.id)
                && conversation.status == records::AgentConversationStatus::Running
                && agent_chat::turn_is_active(&conversation.frontend_chat_key)
        }) {
            return Err("Stop this Agent's active turn before deleting it.".to_string());
        }
        workspace
            .agent_conversations
            .retain(|conversation| !ids.contains(&conversation.id));
        workspace
            .agent_conversation_messages
            .retain(|message| !ids.contains(&message.conversation_id));
        Ok(ids.len())
    })
}

fn detect_project(root: &Path) -> ProjectDetection {
    let detection = detect::detect(root);
    let git = git::inspect(root, &ContextLimits::default());
    let accessible = fs::read_dir(root).is_ok();

    let mut warnings = git.repository_warnings.clone();
    if detection.is_empty {
        warnings.push("This folder looks empty.".to_string());
    }
    if !accessible {
        warnings.push("This folder could not be read.".to_string());
    }

    ProjectDetection {
        languages: detection.languages,
        frameworks: detection.framework.into_iter().collect(),
        is_git_repository: git.is_repository,
        detection_warnings: warnings,
        folder_accessible: accessible,
    }
}

/// Opens a project, refreshing its detection, Git state and accessibility.
#[tauri::command]
fn open_project(app: AppHandle, path: String) -> Result<OpenedProject, String> {
    let canonical = validate_project_path(&path)?;
    let canonical_path = canonical.to_string_lossy().into_owned();
    let name = project_name(&canonical);
    let detection = detect_project(&canonical);

    with_workspace(&app, |workspace| {
        let id = records::touch_project(workspace, &canonical_path, &name, Some(detection));
        let project = workspace
            .projects
            .iter()
            .find(|project| project.id == id)
            .cloned()
            .ok_or_else(|| "Could not record the opened project.".to_string())?;

        let mut projects = workspace.projects.clone();
        projects.sort_by_key(|project| std::cmp::Reverse(project.last_opened_at));
        Ok(OpenedProject { project, projects })
    })
}

/// Removes a project from FlagForge AI and cascades through everything that hangs
/// off it. The folder on disk is never read, moved or deleted here.
#[tauri::command]
fn forget_project(app: AppHandle, path: String) -> Result<Vec<ProjectRecord>, String> {
    // A session belongs to the project it was started in, so it is stopped
    // before the records that describe it are removed.
    if let Some(project_id) = load_workspace(&app)?
        .projects
        .iter()
        .find(|project| project.canonical_path == path)
        .map(|project| project.id.clone())
    {
        session_manager(&app).stop_project_sessions(&project_id, &session_events(&app));
    }

    with_workspace(&app, |workspace| {
        records::forget_project(workspace, &path);
        let mut projects = workspace.projects.clone();
        projects.sort_by_key(|project| std::cmp::Reverse(project.last_opened_at));
        Ok(projects)
    })
}

/// Builds the read-only context for a project. The prompt only steers which
/// files are considered relevant; it is never written anywhere by this command.
#[tauri::command]
fn prepare_project_context(path: String, prompt: String) -> Result<ProjectContext, String> {
    let root = validate_project_path(&path)?;
    let prompt = task::validate_prompt(&prompt, false)?;
    Ok(context::build(&root, &prompt, &ContextLimits::default()))
}

#[tauri::command]
fn load_task_state(app: AppHandle, path: String) -> Result<ProjectTaskState, String> {
    let root = validate_project_path(&path)?;
    Ok(records::project_state(
        &load_workspace(&app)?,
        &root.to_string_lossy(),
    ))
}

/// Saves the single draft FlagForge AI keeps per project.
#[tauri::command]
fn save_task_draft(app: AppHandle, path: String, prompt: String) -> Result<TaskRequest, String> {
    let root = validate_project_path(&path)?;
    let project_path = root.to_string_lossy().into_owned();
    let prompt = task::validate_prompt(&prompt, false)?;

    with_workspace(&app, |workspace| {
        Ok(records::upsert_task(
            workspace,
            &project_path,
            &project_name(&root),
            prompt,
            TaskStatus::Draft,
        ))
    })
}

/// One planning attempt: recorded as a planner agent run with an append-only
/// event trail. Nothing in the project is written or executed.
#[tauri::command]
fn create_task_plan(
    app: AppHandle,
    path: String,
    prompt: String,
) -> Result<planner::PlanningOutcome, String> {
    let root = validate_project_path(&path)?;
    let project_path = root.to_string_lossy().into_owned();
    let prompt = task::validate_prompt(&prompt, true)?;
    let name = project_name(&root);
    let detection = detect_project(&root);

    with_workspace(&app, |workspace| {
        let project_id = records::touch_project(workspace, &project_path, &name, Some(detection));
        let task =
            records::upsert_task(workspace, &project_path, &name, prompt, TaskStatus::Planned);
        let project = workspace
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
            .ok_or_else(|| "Could not record the project for this run.".to_string())?;

        Ok(planner::run_planning(
            workspace,
            &root,
            project,
            task,
            &ContextLimits::default(),
            &ModelCatalog::builtin(),
            &ProviderRegistry::builtin(),
        ))
    })
}

/// Planner run history for a project, newest run first.
#[tauri::command]
fn list_agent_runs(app: AppHandle, path: String) -> Result<Vec<AgentRunRecord>, String> {
    let root = validate_project_path(&path)?;
    let workspace = load_workspace(&app)?;
    let canonical_path = root.to_string_lossy().into_owned();

    Ok(workspace
        .projects
        .iter()
        .find(|project| project.canonical_path == canonical_path)
        .map(|project| {
            let mut runs: Vec<AgentRunRecord> = workspace
                .agent_runs
                .iter()
                .filter(|run| run.project_id == project.id)
                .cloned()
                .collect();
            runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));
            runs
        })
        .unwrap_or_default())
}

#[tauri::command]
fn list_agent_events(app: AppHandle, run_id: String) -> Result<Vec<AgentEventRecord>, String> {
    Ok(records::events_for_run(&load_workspace(&app)?, &run_id))
}

#[tauri::command]
fn model_catalog() -> ModelCatalog {
    ModelCatalog::builtin()
}

/// Detection only. Takes no arguments, so the renderer cannot influence what is
/// run: each runtime's own `--version` and its own sign-in status command, and
/// nothing else. No agent session is started and no prompt is ever sent.
///
/// Runs on a blocking thread because a CLI that hangs must not freeze the UI.
#[tauri::command]
async fn detect_runtimes(app: AppHandle) -> Result<Vec<runtime::RuntimeDetection>, String> {
    detect_on_blocking_thread(app).await
}

#[tauri::command]
async fn list_installed_skills(
    app: AppHandle,
    project_path: Option<String>,
) -> Result<Vec<skills::InstalledSkill>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        let runtimes = runtime::detect_all();
        Ok(skills::discover_skills(&runtimes, project_path.as_deref()))
    })
    .await
    .map_err(|error| format!("Skill discovery did not complete: {error}"))?
}

#[tauri::command]
async fn list_skill_install_providers(
    app: AppHandle,
) -> Result<Vec<skills::SkillInstallProvider>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        skills::skill_install_providers(&runtime::detect_all())
    })
    .await
    .map_err(|error| format!("Skill install targets could not be loaded: {error}"))
}

#[tauri::command]
async fn install_skill_from_github(
    app: AppHandle,
    url: String,
    preferred_runtime_id: Option<String>,
) -> Result<skills::SkillInstallResult, String> {
    let state_path = app_data_file(&app, "managed-skills.json")?;
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        let runtimes = runtime::detect_all();
        skills::install_skill_from_github(
            &url,
            preferred_runtime_id.as_deref(),
            &runtimes,
            &state_path,
        )
    })
    .await
    .map_err(|error| format!("Skill installation did not complete: {error}"))?
}

#[tauri::command]
async fn resolve_skill_invocation(
    app: AppHandle,
    provider_id: String,
    project_path: Option<String>,
    raw_input: String,
    force_prompt_expansion: bool,
) -> Result<skills::SkillResolution, String> {
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        let runtimes = runtime::detect_all();
        Ok(skills::resolve_skill_invocation(
            &provider_id,
            project_path.as_deref(),
            &raw_input,
            &runtimes,
            force_prompt_expansion,
        ))
    })
    .await
    .map_err(|error| format!("Skill resolution did not complete: {error}"))?
}

#[tauri::command]
async fn skill_reconciliation_plan(
    app: AppHandle,
    skill_id: String,
    project_path: Option<String>,
    provider_ids: Option<Vec<String>>,
) -> Result<skills::SkillReconciliationPlan, String> {
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        let runtimes = runtime::detect_all();
        skills::reconciliation_plan(
            &skill_id,
            project_path.as_deref(),
            provider_ids.as_deref(),
            &runtimes,
        )
    })
    .await
    .map_err(|error| format!("Skill reconciliation plan did not complete: {error}"))?
}

#[tauri::command]
async fn apply_skill_reconciliation(
    app: AppHandle,
    skill_id: String,
    project_path: Option<String>,
    provider_ids: Option<Vec<String>>,
) -> Result<skills::SkillReconciliationResult, String> {
    let state_path = app_data_file(&app, "managed-skills.json")?;
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        let runtimes = runtime::detect_all();
        skills::apply_reconciliation(
            &state_path,
            &skill_id,
            project_path.as_deref(),
            provider_ids.as_deref(),
            &runtimes,
        )
    })
    .await
    .map_err(|error| format!("Skill reconciliation did not complete: {error}"))?
}

/// Detection reads the workspace and then runs up to two commands per agent,
/// each with a four-second ceiling. All of it goes to a blocking thread: a CLI
/// that hangs must not freeze the window.
async fn detect_on_blocking_thread(
    app: AppHandle,
) -> Result<Vec<runtime::RuntimeDetection>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        // The stored configuration is republished before anything is looked
        // for, so detection reports what a launch would really run rather than
        // what the manifest alone would.
        publish_agent_overrides(&app);
        runtime::detect_all()
    })
    .await
    .map_err(|error| format!("Runtime detection did not complete: {error}"))
}

/// Makes the workspace's stored agent configuration the one detection reads.
///
/// The workspace file is the only writer; this is the one place its contents
/// reach `agents`, and every command that changes an override calls it.
fn publish_agent_overrides(app: &AppHandle) {
    if let Ok(workspace) = load_workspace(app) {
        agents::set_overrides(&workspace.agent_overrides);
        agents::set_auto_permissions(workspace.auto_permissions);
        runtime::invalidate_cache();
        agents::publish_gateway_overrides(&workspace.agent_gateways);
        // Resolve the consolidated vault here, but never fall back to a legacy
        // per-provider item. Legacy credentials are migrated only if an actual
        // launch needs them, so opening the app cannot fan out into prompts.
        let entries: Vec<(String, agents::GatewayLaunchState)> = workspace
            .agent_gateways
            .iter()
            .map(|gateway| {
                let secret = MacOsKeychainCredentialStore
                    .read_vault_only(&agents::gateway_credential_id(&gateway.agent_id))
                    .ok()
                    .flatten();
                (
                    gateway.agent_id.clone(),
                    agents::resolve_gateway_launch(gateway, secret),
                )
            })
            .collect();
        agents::publish_gateway_launch(&entries);
    }
}

/// What the auto-permissions answer is, and which agents can act on it.
///
/// The id list is the manifest's own, so a settings screen states the real
/// reach of the setting rather than implying every installed agent honours it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoPermissionsView {
    pub enabled: bool,
    pub supported_agent_ids: Vec<String>,
    pub swarm_supported_agent_ids: Vec<String>,
}

fn auto_permissions_view(enabled: bool) -> AutoPermissionsView {
    AutoPermissionsView {
        enabled,
        supported_agent_ids: agents::agents_with_auto_mode()
            .into_iter()
            .map(str::to_string)
            .collect(),
        swarm_supported_agent_ids: agents::agents_with_explicit_auto_mode()
            .into_iter()
            .map(str::to_string)
            .collect(),
    }
}

/// Reads the stored answer, for a screen that has to show it before it is set.
#[tauri::command]
async fn auto_permissions(app: AppHandle) -> Result<AutoPermissionsView, String> {
    let workspace = load_workspace(&app)?;
    Ok(auto_permissions_view(workspace.auto_permissions))
}

/// Stores whether panes open in their agent's auto mode.
///
/// A yes/no and nothing else: the renderer never names a flag. Which flag each
/// agent gets is the manifest's decision, made in Rust at launch.
#[tauri::command]
async fn set_auto_permissions(
    app: AppHandle,
    enabled: bool,
) -> Result<AutoPermissionsView, String> {
    with_workspace(&app, |workspace| {
        workspace.auto_permissions = enabled;
        Ok(())
    })?;
    // Republished rather than stored twice: the workspace file stays the only
    // writer, exactly as it is for an agent override.
    publish_agent_overrides(&app);
    Ok(auto_permissions_view(enabled))
}

/// Stores what the user changed about one agent: its executable, its arguments,
/// for a custom agent the *names* of variables to forward, and where inside the
/// project it runs.
///
/// This is the one command that carries anything about what runs, and it is a
/// configuration screen rather than a launch: the value is validated in
/// `agents::validate_override` — a real runnable file, no flag that removes the
/// agent's own approvals, bare variable names only, no path that leaves the
/// project — and then written to the workspace. A launch still names an agent
/// by id and resolves everything else in Rust from what was stored here.
#[tauri::command]
async fn configure_agent(
    app: AppHandle,
    configuration: agents::AgentOverride,
) -> Result<Vec<runtime::RuntimeDetection>, String> {
    let stored = agents::validate_override(&configuration)?;
    // An override that changes nothing is removed rather than stored, so
    // "reset" and "save the defaults back" are the same act.
    let unchanged = agents::AgentOverride {
        agent_id: stored.agent_id.clone(),
        ..Default::default()
    };
    with_workspace(&app, |workspace| {
        workspace
            .agent_overrides
            .retain(|entry| entry.agent_id != stored.agent_id);
        if stored != unchanged {
            workspace.agent_overrides.push(stored.clone());
        }
        Ok(())
    })?;
    publish_agent_overrides(&app);
    Ok(runtime::detect_all())
}

/* --- provider accounts ---
 *
 * Several sign-ins per CLI. An account is a *directory* — see accounts.rs —
 * so nothing in this section reads, writes or transports a credential.
 */

/// One account plus the two things only the backend can answer about it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ProviderAccountsView {
    accounts: Vec<accounts::ProviderAccount>,
    /// Agent ids whose CLI documents a config-home variable. The screen greys
    /// out "Add account" for the rest rather than creating folders nothing reads.
    switchable: Vec<String>,
}

#[derive(Clone)]
struct RunningProviderLogin {
    child: Arc<Mutex<Child>>,
    cancelled: Arc<AtomicBool>,
}

fn running_provider_logins() -> &'static Mutex<HashMap<String, RunningProviderLogin>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, RunningProviderLogin>>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Publishes the stored accounts to the copy `plan_launch` reads.
fn publish_provider_accounts(app: &AppHandle) {
    let Ok(root) = app.path().app_data_dir() else {
        return;
    };
    if let Ok(workspace) = load_workspace(app) {
        accounts::publish(&workspace.provider_accounts, &root);
        let _ = app.emit("provider-accounts-changed", ());
    }
}

fn provider_accounts_view(app: &AppHandle) -> Result<ProviderAccountsView, String> {
    Ok(ProviderAccountsView {
        accounts: load_workspace(app)?.provider_accounts,
        switchable: agents::MANIFESTS
            .iter()
            .filter(|manifest| accounts::supports_switching(manifest.id))
            .map(|manifest| manifest.id.to_string())
            .collect(),
    })
}

#[tauri::command]
fn provider_accounts(app: AppHandle) -> Result<ProviderAccountsView, String> {
    provider_accounts_view(&app)
}

/// Adds an empty sign-in slot: a named directory and nothing else.
///
/// The folder is created here but never filled by FlagForge AI — the CLI's own
/// `login` writes into it the first time a session runs under this account.
#[tauri::command]
fn add_provider_account(
    app: AppHandle,
    agent_id: String,
    label: String,
) -> Result<ProviderAccountsView, String> {
    if !accounts::supports_switching(&agent_id) {
        return Err("That agent's CLI has no documented way to switch accounts.".to_string());
    }
    let label = accounts::validate_label(&label)?;
    let id = store::unique_id("acc");
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Could not resolve the FlagForge AI data folder: {e}"))?;
    std::fs::create_dir_all(accounts::directory(&root, &id))
        .map_err(|e| format!("Could not create the account folder: {e}"))?;

    with_workspace(&app, |workspace| {
        workspace.provider_accounts.push(accounts::ProviderAccount {
            id: id.clone(),
            agent_id: agent_id.clone(),
            label,
            // Added, not switched to. Signing somebody out of the account they
            // are working in because they created another is a surprise.
            active: false,
            created_at: store::now_millis(),
        });
        Ok(())
    })?;
    publish_provider_accounts(&app);
    provider_accounts_view(&app)
}

/// Runs the CLI's own browser login with its config home pointed at one saved
/// profile. The renderer supplies only the profile id: the executable,
/// arguments, environment-variable name and directory are all resolved here.
#[tauri::command]
async fn login_provider_account(
    app: AppHandle,
    account_id: String,
) -> Result<ProviderAccountsView, String> {
    let account = load_workspace(&app)?
        .provider_accounts
        .into_iter()
        .find(|entry| entry.id == account_id)
        .ok_or_else(|| "That account is no longer saved.".to_string())?;
    let variable = accounts::config_home_var(&account.agent_id)
        .ok_or_else(|| "That agent's CLI has no isolated sign-in flow.".to_string())?;
    let args = accounts::login_args(&account.agent_id)
        .ok_or_else(|| "That agent's CLI has no documented sign-in command.".to_string())?;
    let root = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Could not resolve the FlagForge AI data folder: {error}"))?;
    let directory = accounts::checked_directory(&root, &account.id)
        .ok_or_else(|| "That saved account id is not valid.".to_string())?;
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("Could not prepare the account folder: {error}"))?;

    let detection = runtime::detect_one(&account.agent_id)
        .ok_or_else(|| "That agent is no longer available.".to_string())?;
    let executable = detection.executable_path.ok_or_else(|| {
        format!(
            "Install or configure {} before signing in.",
            detection.display_name
        )
    })?;
    let mut environment = session::sanitized_environment();
    environment.retain(|(key, _)| key != variable);
    environment.push((variable.to_string(), directory.display().to_string()));
    let account_key = account.id.clone();
    let executable = PathBuf::from(executable);
    let login_args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();

    tauri::async_runtime::spawn_blocking(move || {
        if running_provider_logins()
            .lock()
            .map_err(|_| "The sign-in coordinator is unavailable.".to_string())?
            .contains_key(&account_key)
        {
            return Err("Sign-in is already running for that profile.".to_string());
        }

        let invocation = crate::process::invocation(&executable, &login_args);
        let child = crate::process::command(&invocation.program)
            .args(&invocation.args)
            .current_dir(directory)
            .env_clear()
            .envs(environment)
            .stdin(Stdio::null())
            // Login output may contain a short-lived authorization URL or code.
            // The vendor opens the browser; none of that output enters the app.
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("The provider sign-in could not start: {error}"))?;
        let child = Arc::new(Mutex::new(child));
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut running = running_provider_logins()
                .lock()
                .map_err(|_| "The sign-in coordinator is unavailable.".to_string())?;
            if running.contains_key(&account_key) {
                let _ = child.lock().map(|mut child| child.kill());
                return Err("Sign-in is already running for that profile.".to_string());
            }
            running.insert(
                account_key.clone(),
                RunningProviderLogin {
                    child: child.clone(),
                    cancelled: cancelled.clone(),
                },
            );
        }

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10 * 60);
        let status = loop {
            let status = child
                .lock()
                .map_err(|_| "The sign-in process is unavailable.".to_string())?
                .try_wait()
                .map_err(|error| format!("The provider sign-in could not be checked: {error}"))?;
            if let Some(status) = status {
                break Some(status);
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.lock().map(|mut child| child.kill());
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        if let Ok(mut running) = running_provider_logins().lock() {
            running.remove(&account_key);
        }

        if cancelled.load(Ordering::Relaxed) {
            return Err("Sign-in was cancelled.".to_string());
        }
        match status {
            Some(status) if status.success() => Ok(()),
            Some(_) => Err("The provider did not complete sign-in. You can try again.".to_string()),
            None => Err("Sign-in timed out after 10 minutes. You can try again.".to_string()),
        }
    })
    .await
    .map_err(|error| format!("The provider sign-in task failed: {error}"))??;

    provider_accounts_view(&app)
}

#[tauri::command]
fn cancel_provider_account_login(account_id: String) -> Result<(), String> {
    let running = running_provider_logins()
        .lock()
        .map_err(|_| "The sign-in coordinator is unavailable.".to_string())?
        .get(&account_id)
        .cloned();
    let Some(running) = running else {
        return Ok(());
    };
    running.cancelled.store(true, Ordering::Relaxed);
    let result = running
        .child
        .lock()
        .map_err(|_| "The sign-in process is unavailable.".to_string())?
        .kill()
        .map_err(|error| format!("The provider sign-in could not be cancelled: {error}"));
    result
}

#[tauri::command]
fn activate_provider_account(
    app: AppHandle,
    account_id: String,
) -> Result<ProviderAccountsView, String> {
    with_workspace(&app, |workspace| {
        if accounts::activate(&mut workspace.provider_accounts, &account_id) {
            Ok(())
        } else {
            Err("That account is no longer saved.".to_string())
        }
    })?;
    publish_provider_accounts(&app);
    provider_accounts_view(&app)
}

/// Switches an agent back to whatever login its CLI uses by itself.
#[tauri::command]
fn use_system_default_account(
    app: AppHandle,
    agent_id: String,
) -> Result<ProviderAccountsView, String> {
    with_workspace(&app, |workspace| {
        for entry in workspace
            .provider_accounts
            .iter_mut()
            .filter(|entry| entry.agent_id == agent_id)
        {
            entry.active = false;
        }
        Ok(())
    })?;
    publish_provider_accounts(&app);
    provider_accounts_view(&app)
}

/// Forgets an account and deletes the folder holding its sign-in.
///
/// The directory goes with the record. Leaving it behind would keep a live
/// login on disk for an account the user believes they removed — which is the
/// one thing this feature must not do.
#[tauri::command]
fn remove_provider_account(
    app: AppHandle,
    account_id: String,
) -> Result<ProviderAccountsView, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Could not resolve the FlagForge AI data folder: {e}"))?;
    let directory = accounts::checked_directory(&root, &account_id)
        .ok_or_else(|| "That saved account id is not valid.".to_string())?;
    with_workspace(&app, |workspace| {
        if !workspace
            .provider_accounts
            .iter()
            .any(|entry| entry.id == account_id)
        {
            return Err("That account is no longer saved.".to_string());
        }
        accounts::remove(&mut workspace.provider_accounts, &account_id);
        Ok(())
    })?;
    // After the record is gone, so a failed delete cannot leave the account
    // listed but signed out.
    let _ = std::fs::remove_dir_all(directory);
    publish_provider_accounts(&app);
    provider_accounts_view(&app)
}

/* --- third-party gateway overrides ---
 *
 * One opt-in points a built-in CLI at a third-party Anthropic-compatible
 * gateway. The base URL and model are stored in the workspace; the key is
 * stored in the OS keychain under a credential id derived in Rust, and the
 * renderer never names one. */

/// One supported agent's gateway state, for the settings screen.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentGatewayView {
    agent_id: String,
    display_name: String,
    configured: bool,
    base_url: String,
    model: Option<String>,
    /// The keychain credential id, so the screen can save and remove the key
    /// through the existing provider-credential commands.
    credential_id: String,
    key: CredentialStatus,
}

fn agent_gateway_view(
    workspace: &records::Workspace,
    store: &impl CredentialStore,
    manifest: &agents::AgentManifest,
) -> AgentGatewayView {
    let gateway = workspace
        .agent_gateways
        .iter()
        .find(|entry| entry.agent_id == manifest.id);
    let credential_id = agents::gateway_credential_id(manifest.id);
    AgentGatewayView {
        agent_id: manifest.id.to_string(),
        display_name: manifest.display_name.to_string(),
        configured: gateway.is_some(),
        base_url: gateway
            .map(|entry| entry.base_url.clone())
            .unwrap_or_default(),
        model: gateway.and_then(|entry| entry.model.clone()),
        key: store.status(&credential_id),
        credential_id,
    }
}

/// Every agent whose CLI documents a gateway mapping, configured or not.
#[tauri::command]
fn agent_gateways(app: AppHandle) -> Result<Vec<AgentGatewayView>, String> {
    let workspace = load_workspace(&app)?;
    let store = credential_store();
    Ok(agents::agents_with_gateway()
        .into_iter()
        .filter_map(agents::manifest)
        .map(|manifest| agent_gateway_view(&workspace, &store, manifest))
        .collect())
}

/// Stores where one agent's CLI points: a base URL and an optional model.
///
/// The key is saved separately through `save_provider_credential`, under the
/// credential id this view carries — the two acts stay what they are, and a
/// change of key does not re-save the whole configuration.
#[tauri::command]
async fn configure_agent_gateway(
    app: AppHandle,
    agent_id: String,
    base_url: String,
    model: Option<String>,
) -> Result<Vec<AgentGatewayView>, String> {
    let stored = agents::validate_gateway(&agents::GatewayOverride {
        agent_id,
        base_url,
        model,
    })?;
    with_workspace(&app, |workspace| {
        workspace
            .agent_gateways
            .retain(|entry| entry.agent_id != stored.agent_id);
        workspace.agent_gateways.push(stored);
        Ok(())
    })?;
    publish_agent_overrides(&app);
    agent_gateways(app)
}

/// Drops one agent's gateway override, and the key it pointed at.
///
/// The key goes with the override: leaving it in the keychain would keep a
/// live gateway credential for a gateway the user believes they removed.
#[tauri::command]
async fn remove_agent_gateway(
    app: AppHandle,
    agent_id: String,
) -> Result<Vec<AgentGatewayView>, String> {
    if agents::manifest(&agent_id).is_none() {
        return Err(format!("`{agent_id}` is not a known agent."));
    }
    with_workspace(&app, |workspace| {
        workspace
            .agent_gateways
            .retain(|entry| entry.agent_id != agent_id);
        Ok(())
    })?;
    let _ = credential_store().remove(&agents::gateway_credential_id(&agent_id));
    publish_agent_overrides(&app);
    agent_gateways(app)
}

/// Drops one agent's stored configuration, putting it back to its manifest.
#[tauri::command]
fn reset_agent(app: AppHandle, agent_id: String) -> Result<Vec<runtime::RuntimeDetection>, String> {
    if agents::manifest(&agent_id).is_none() {
        return Err(format!("`{agent_id}` is not a known agent."));
    }
    with_workspace(&app, |workspace| {
        workspace
            .agent_overrides
            .retain(|entry| entry.agent_id != agent_id);
        Ok(())
    })?;
    publish_agent_overrides(&app);
    Ok(runtime::detect_all())
}

/* --- runtime sessions ---
 *
 * The renderer sends two ids and a terminal size. It cannot name an executable,
 * an argument, a shell or a directory: those are resolved here from the runtime
 * detector and the stored workspace.
 */

/// Puts session events on Tauri's bus and keeps the agent run in step. Every
/// payload carries its session id, so a pane ignores anything not its own.
struct TauriSessionEvents<R: tauri::Runtime> {
    app: AppHandle<R>,
    events: std::sync::Arc<remote::events::EventHub>,
}

impl<R: tauri::Runtime> session::SessionEvents for TauriSessionEvents<R> {
    fn output(&self, event: session::RuntimeOutputEvent) {
        if let Some(activity) = self
            .app
            .try_state::<std::sync::Arc<agent_activity::ActivityManager>>()
        {
            // Activity is optional metadata, not part of terminal transport.
            // Its native watchers can wait for callbacks: a synchronous lookup
            // here previously stopped every PTY pump behind one shared lock.
            // Lifecycle status events register the owning activity session.
            activity.enqueue_output(&event.owner.session_id, &event.data);
        }
        // Remote subscribers are rare. Serialising every PTY chunk into JSON
        // for an empty hub was a measurable cost on the reader thread, which
        // is also the thread that has to keep up with typing.
        if self.events.has_subscribers() {
            self.events.publish(
                remote::events::EventType::RuntimeOutput,
                Some(&event.owner.project_id),
                Some(&event.owner.session_id),
                None,
                Some(event.sequence),
                serde_json::to_value(&event).unwrap_or_default(),
            );
        }
        let _ = self.app.emit(session::EVENT_OUTPUT, event);
    }

    fn status(&self, event: session::RuntimeStatusEvent) {
        if let Some(activity) = self
            .app
            .try_state::<std::sync::Arc<agent_activity::ActivityManager>>()
        {
            if matches!(
                event.status,
                session::RuntimeSessionStatus::Starting | session::RuntimeSessionStatus::Running
            ) {
                if let Some(record) =
                    session_manager(&self.app).get_session(&event.owner.session_id)
                {
                    activity.start(
                        self.app.clone(),
                        &record,
                        session_manager(&self.app).process_id(&event.owner.session_id),
                    );
                }
            } else {
                activity.update_status(&event.owner.session_id, event.status);
            }
        }
        self.events.publish(
            if event.status == session::RuntimeSessionStatus::Preparing {
                remote::events::EventType::AgentSessionStarted
            } else {
                remote::events::EventType::AgentSessionStatusChanged
            },
            Some(&event.owner.project_id),
            Some(&event.owner.session_id),
            None,
            None,
            serde_json::to_value(&event).unwrap_or_default(),
        );
        let _ = self.app.emit(session::EVENT_STATUS, event);
    }

    fn exited(&self, event: session::RuntimeExitEvent) {
        if let Some(activity) = self
            .app
            .try_state::<std::sync::Arc<agent_activity::ActivityManager>>()
        {
            if let Some(record) = session_manager(&self.app).get_session(&event.owner.session_id) {
                activity.stop(&event.owner.session_id, record.status);
            }
        }
        let run_id = session_manager(&self.app)
            .get_session(&event.owner.session_id)
            .and_then(|record| record.agent_run_id);

        // A process that exited proves nothing about the work, so the run ends
        // rather than completes.
        if let Some(run_id) = run_id {
            let reason = event.termination_reason.clone();
            let _ = with_workspace(&self.app, |workspace| {
                records::end_run(workspace, &run_id, None);
                if let Some(run) = workspace
                    .agent_runs
                    .iter()
                    .find(|run| run.id == run_id)
                    .cloned()
                {
                    records::append_event(
                        workspace,
                        &run,
                        "process_exited",
                        &reason,
                        serde_json::json!({ "exitCode": event.exit_code }),
                    );
                }
                Ok(())
            });
        }

        self.events.publish(
            remote::events::EventType::RuntimeSessionExited,
            Some(&event.owner.project_id),
            Some(&event.owner.session_id),
            None,
            None,
            serde_json::to_value(&event).unwrap_or_default(),
        );
        let _ = self.app.emit(session::EVENT_EXITED, event);
    }
}

fn session_manager<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> std::sync::Arc<session::SessionManager> {
    app.state::<std::sync::Arc<session::SessionManager>>()
        .inner()
        .clone()
}

fn session_events<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> std::sync::Arc<dyn session::SessionEvents> {
    std::sync::Arc::new(TauriSessionEvents {
        app: app.clone(),
        events: app
            .state::<std::sync::Arc<remote::events::EventHub>>()
            .inner()
            .clone(),
    })
}

/// One pane's launch, resolved and recorded but not yet spawned.
struct PreparedLaunch {
    plan: session::LaunchPlan,
    request: session::SessionRequest,
    run_id: String,
}

/// Resolves a launch and records its agent run.
///
/// The run record is written *before* the process starts so a failed launch
/// still leaves history. Every workspace write happens here, on the calling
/// thread, so the parallel spawn that follows never touches the workspace file.
/// A worker's launch: the working directory is the project it belongs to.
fn prepare_launch<R: tauri::Runtime>(
    app: &AppHandle<R>,
    project_id: &str,
    runtime_id: &str,
    owner: session::SessionRequest,
    extra_args: &[String],
) -> Result<PreparedLaunch, String> {
    prepare_launch_in(
        app,
        project_id,
        runtime_id,
        Path::new(""),
        None,
        owner,
        extra_args,
    )
}

/// As [`prepare_launch`], but somewhere other than the project.
///
/// `working_directory` is empty for a worker, which means "the project". The
/// Manager Brain passes its own request folder, which must be inside
/// FlagForge AI's app data and must not be the project or anywhere under it.
///
/// `pane_working_directory` is a directory the user chose for one saved pane
/// — re-validated in `session::plan_launch`, never trusted here.
fn prepare_launch_in<R: tauri::Runtime>(
    app: &AppHandle<R>,
    project_id: &str,
    runtime_id: &str,
    working_directory: &Path,
    pane_working_directory: Option<&Path>,
    owner: session::SessionRequest,
    // Documented CLI flags built by `models`. Empty for every launch that is
    // not a Manager one; never supplied by the renderer.
    extra_args: &[String],
) -> Result<PreparedLaunch, String> {
    let workspace = load_workspace(app)?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .cloned()
        .ok_or_else(|| "That project is not in this workspace.".to_string())?;
    let task_id = records::latest_task_id(&workspace, &project.id);

    // Revalidates the runtime, its executable and the project path every time,
    // however many panes are starting.
    // An explicit directory replaces the project's, and is checked to be one
    // FlagForge AI owns rather than trusted because of where it came from.
    // A pane's own chosen directory rides along beside it and is re-validated
    // inside `plan_launch`.
    let launch_directory = if working_directory.as_os_str().is_empty() {
        project.canonical_path.clone()
    } else {
        let owned = manager_root_dir(app)?;
        let canonical_owned = fs::canonicalize(&owned).unwrap_or(owned);
        let canonical_here = fs::canonicalize(working_directory)
            .map_err(|_| "The Manager's folder could not be reached.".to_string())?;
        if !canonical_here.starts_with(&canonical_owned) {
            return Err("That is not a folder FlagForge AI owns.".to_string());
        }
        // And never the project, nor anywhere inside it.
        let project_root = PathBuf::from(&project.canonical_path);
        if canonical_here.starts_with(&project_root) || project_root.starts_with(&canonical_here) {
            return Err("The Manager may not run inside the project folder.".to_string());
        }
        canonical_here.to_string_lossy().into_owned()
    };

    let plan = {
        // `detect_one` re-runs the CLI's own `--version` on every single
        // launch, so this span is a subprocess round trip, not bookkeeping.
        let mut span = span!("launch.plan_launch");
        span.detail(runtime_id.to_string());
        session::plan_launch(
            &project.id,
            Some(&launch_directory),
            runtime_id,
            &runtime::detect_one,
            &|path| validate_project_path(path),
            extra_args,
            pane_working_directory,
        )?
    };

    let terminal_configuration_id = owner.terminal_configuration_id.clone();
    let agent_role = owner.agent_role;
    let ownership = records::RunOwnership {
        workspace_configuration_id: owner.workspace_configuration_id.clone(),
        terminal_configuration_id: terminal_configuration_id.clone(),
    };

    let _record_span = span!("launch.record_run");
    let run = with_workspace(app, |workspace| {
        let run = records::start_run(
            workspace,
            &project.id,
            task_id.as_deref().unwrap_or(""),
            agent_role,
            // FlagForge AI routes no model here: the CLI chooses its own.
            None,
            runtime_id,
            plan.runtime_version.as_deref().unwrap_or(""),
            None,
            ownership,
        );
        for (event_type, message) in [
            ("session_requested", "A Builder session was requested."),
            ("session_confirmed", "The user confirmed the launch."),
            ("process_starting", "Starting the runtime process."),
        ] {
            records::append_event(
                workspace,
                &run,
                event_type,
                message,
                serde_json::json!({
                    "runtimeId": runtime_id,
                    "terminalConfigurationId": terminal_configuration_id,
                }),
            );
        }
        Ok(run)
    })?;

    Ok(PreparedLaunch {
        plan,
        request: session::SessionRequest {
            task_id,
            agent_run_id: Some(run.id.clone()),
            ..owner
        },
        run_id: run.id,
    })
}

/// Records the outcome of one prepared launch. The run is never `Completed`
/// here: a process that started has proved nothing.
fn record_launch_outcome<R: tauri::Runtime>(
    app: &AppHandle<R>,
    run_id: &str,
    outcome: &Result<session::RuntimeSessionRecord, String>,
) {
    let _ = with_workspace(app, |workspace| {
        let Some(run) = workspace
            .agent_runs
            .iter()
            .find(|run| run.id == run_id)
            .cloned()
        else {
            return Ok(());
        };
        match outcome {
            Ok(record) => {
                records::set_run_status(workspace, run_id, records::RunStatus::Running);
                records::append_event(
                    workspace,
                    &run,
                    "process_started",
                    "The runtime process is running.",
                    serde_json::json!({ "sessionId": record.id }),
                );
            }
            Err(error) => {
                records::fail_run(workspace, run_id, error);
                records::append_event(
                    workspace,
                    &run,
                    "process_failed",
                    error,
                    serde_json::json!({}),
                );
            }
        }
        Ok(())
    });
}

/// How many sessions a workspace may hold at once, from its saved policy.
fn workspace_capacity(app: &AppHandle, workspace_configuration_id: &str) -> Result<u32, String> {
    load_workspace(app)?
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == workspace_configuration_id)
        .map(|configuration| configuration.concurrency.maximum_concurrent_sessions)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())
}

/// The directory a saved pane starts in, if the user gave it one.
///
/// Read from the stored configuration every time rather than carried along:
/// the user may change a pane's folder at any moment, and a launch must see
/// the latest choice. `None` is the ordinary answer — most panes run in the
/// project root.
fn pane_working_dir<R: tauri::Runtime>(
    app: &AppHandle<R>,
    workspace_configuration_id: Option<&str>,
    terminal_configuration_id: Option<&str>,
) -> Option<PathBuf> {
    let workspace_id = workspace_configuration_id?;
    let terminal_id = terminal_configuration_id?;
    let Ok(workspace) = load_workspace(app) else {
        return None;
    };
    workspace
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == workspace_id)?
        .terminals
        .iter()
        .find(|terminal| terminal.id == terminal_id)?
        .working_dir
        .clone()
        .map(PathBuf::from)
}

/// Starts one interactive runtime session for a project.
///
/// `project_id` is resolved through the stored workspace and `runtime_id`
/// through the runtime detector; the executable, the fixed (empty) argument
/// list and the working directory all come from that resolution. The pane ids
/// are only ever used as labels and ownership keys — never to resolve a program.
// The parameter list is the invoke contract; folding it into a struct would
// change every caller for the sake of a count.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn start_runtime_session(
    app: AppHandle,
    project_id: String,
    runtime_id: String,
    columns: u16,
    rows: u16,
    workspace_configuration_id: Option<String>,
    terminal_configuration_id: Option<String>,
    session_view: Option<String>,
    chat_model: Option<String>,
    chat_effort: Option<String>,
) -> Result<session::RuntimeSessionRecord, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let maximum = match workspace_configuration_id.as_deref() {
            Some(id) => {
                ensure_workspace_execution_allowed(&load_workspace(&app)?, id)?;
                workspace_capacity(&app, id)?
            }
            None => 1,
        };
        // The renderer names a view, a catalog model and a documented effort
        // level; the flags come from the fixed table in `models`, the same way
        // every other launch decision does. Chat sessions run on pipes because
        // the CLI's streaming-input mode refuses a TTY stdin.
        let chat = |plan_mode: bool| {
            models::chat_launch_flags(
                &runtime_id,
                plan_mode,
                chat_model.as_deref(),
                chat_effort.as_deref(),
            )
        };
        let (extra_args, transport) = match session_view.as_deref() {
            None | Some("terminal") => (
                models::terminal_model_flags(&runtime_id, chat_model.as_deref())?,
                session::SessionTransport::Pty,
            ),
            Some("chat-build") => (chat(false)?, session::SessionTransport::Pipes),
            Some("chat-plan") => (chat(true)?, session::SessionTransport::Pipes),
            Some(other) => return Err(format!("`{other}` is not a session view.")),
        };
        launch_runtime_session(
            app,
            &project_id,
            &runtime_id,
            session::SessionRequest {
                agent_role: records::AgentRole::Builder,
                workspace_configuration_id,
                terminal_configuration_id,
                transport,
                columns,
                rows,
                maximum_concurrent: maximum,
                ..Default::default()
            },
            &extra_args,
        )
    })
    .await
    .map_err(|error| format!("The session could not be started: {error}"))?
}

/// Starts an Agent Mode session without a project or workspace. The CLI gets
/// an app-private empty directory only because some runtimes require a cwd; it
/// is intentionally absent from the session record.
///
/// This command is Claude Code's resident structured stream. Agent Mode never
/// accepts a PTY request; Codex and OpenCode use `agent_chat_turn` instead.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn start_agent_session(
    app: AppHandle,
    terminal_configuration_id: String,
    runtime_id: String,
    plan_mode: bool,
    terminal: bool,
    columns: u16,
    rows: u16,
    chat_model: Option<String>,
    chat_effort: Option<String>,
    computer_use_enabled: Option<bool>,
) -> Result<session::RuntimeSessionRecord, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if terminal {
            return Err(
                "Agent Mode uses native chat and cannot launch a provider terminal.".to_string(),
            );
        }
        let root = app
            .path()
            .app_data_dir()
            .map_err(|e| format!("Could not resolve the ProofSpace data folder: {e}"))?
            .join("agent-runtime")
            .join(format!("session-{}", store::now_millis()));
        fs::create_dir_all(&root)
            .map_err(|_| "The Agent runtime directory could not be prepared.".to_string())?;
        let flags = models::chat_launch_flags(
            &runtime_id,
            plan_mode,
            chat_model.as_deref(),
            chat_effort.as_deref(),
        )?;
        let mut plan = session::plan_agent_launch(&runtime_id, &root, &flags, true)?;
        if computer_use_enabled.unwrap_or(true) {
            computer_use::apply_to_plan(&mut plan, computer_use::ComputerUseOrigin::LocalAgentMode);
        }
        simulator_manager::apply_to_plan(&mut plan);
        session_manager(&app).start_session(
            &plan,
            session::SessionRequest {
                transport: session::SessionTransport::Pipes,
                terminal_configuration_id: Some(terminal_configuration_id),
                columns,
                rows,
                expose_working_directory: false,
                maximum_concurrent: session::machine_session_capacity(),
                ..Default::default()
            },
            session_events(&app),
        )
    })
    .await
    .map_err(|error| format!("The Agent session could not be started: {error}"))?
}

/// Starts one pane's session.
///
/// Takes `SWARM_LIFECYCLE` for the same reason every other start path does: a
/// deletion reads which sessions a workspace owns and then forgets the
/// workspace, and a start landing in that window leaves a live PTY that no
/// record owns, no pane shows and nothing can stop.
fn launch_runtime_session<R: tauri::Runtime>(
    app: AppHandle<R>,
    project_id: &str,
    runtime_id: &str,
    owner: session::SessionRequest,
    extra_args: &[String],
) -> Result<session::RuntimeSessionRecord, String> {
    let _lifecycle = SWARM_LIFECYCLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let pane_dir = pane_working_dir(
        &app,
        owner.workspace_configuration_id.as_deref(),
        owner.terminal_configuration_id.as_deref(),
    );
    let prepared = prepare_launch_in(
        &app,
        project_id,
        runtime_id,
        Path::new(""),
        pane_dir.as_deref(),
        owner,
        extra_args,
    )?;
    let outcome =
        session_manager(&app).start_session(&prepared.plan, prepared.request, session_events(&app));
    record_launch_outcome(&app, &prepared.run_id, &outcome);
    outcome
}

/// What starting one pane produced. Reported per pane so a partial startup can
/// be shown honestly rather than as one all-or-nothing result.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalStartOutcome {
    terminal_configuration_id: String,
    session_id: Option<String>,
    started: bool,
    /// Redacted before it leaves Rust.
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceStartSummary {
    workspace_configuration_id: String,
    requested: usize,
    started: usize,
    failed: usize,
    /// Panes with no runtime assigned. Never launched, never counted as failed.
    skipped_unassigned: usize,
    outcomes: Vec<TerminalStartOutcome>,
}

/// Starts every assigned pane of a saved workspace that is not already running.
///
/// This is the only path that starts more than one process, and it is reached
/// only from an explicit confirmation in the renderer. It never runs on its own
/// at app launch: a reopened workspace waits for a click.
#[tauri::command]
async fn start_workspace_sessions(
    app: AppHandle,
    workspace_configuration_id: String,
    columns: u16,
    rows: u16,
) -> Result<WorkspaceStartSummary, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launch_workspace_sessions(app, &workspace_configuration_id, columns, rows)
    })
    .await
    .map_err(|error| format!("The sessions could not be started: {error}"))?
}

fn launch_workspace_sessions(
    app: AppHandle,
    workspace_configuration_id: &str,
    columns: u16,
    rows: u16,
) -> Result<WorkspaceStartSummary, String> {
    // The other multi-process start path. Without this lock a deletion could
    // read which sessions a workspace owns, this could start eight more against
    // the same workspace, and deletion would then forget the workspace out from
    // under every one of them: live PTYs no record owns and nothing will stop.
    // Held for the whole function, which is why no rollback is needed — a
    // deletion cannot begin until the last pane here has been accounted for.
    let _lifecycle = SWARM_LIFECYCLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let manager = session_manager(&app);

    let configuration = load_workspace(&app)?
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == workspace_configuration_id)
        .cloned()
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    ensure_workspace_execution_allowed(&load_workspace(&app)?, workspace_configuration_id)?;

    let project_id = configuration.project_id.clone();
    let policy = configuration.concurrency.clone();
    let mut skipped_unassigned = 0;
    let mut outcomes: Vec<TerminalStartOutcome> = Vec::new();

    // Only assigned panes without a live session are candidates. An unassigned
    // pane is skipped, never launched with some default runtime.
    let mut prepared: Vec<(PreparedLaunch, String)> = Vec::new();
    for terminal in &configuration.terminals {
        let Some(runtime_id) = terminal.runtime_id.clone() else {
            skipped_unassigned += 1;
            continue;
        };
        if manager.session_for_terminal(&terminal.id).is_some() {
            continue;
        }

        let request = session::SessionRequest {
            agent_role: records::AgentRole::Builder,
            workspace_configuration_id: Some(configuration.id.clone()),
            terminal_configuration_id: Some(terminal.id.clone()),
            columns,
            rows,
            maximum_concurrent: policy.maximum_concurrent_sessions,
            ..Default::default()
        };

        // The pane may have a directory of its own; `None` runs in the project.
        let pane_dir = terminal.working_dir.as_deref().map(PathBuf::from);

        // Resolution and the run record happen here, on one thread, so no two
        // launches race on the workspace file.
        match prepare_launch_in(
            &app,
            &project_id,
            &runtime_id,
            Path::new(""),
            pane_dir.as_deref(),
            request,
            &[],
        ) {
            Ok(launch) => prepared.push((launch, terminal.id.clone())),
            Err(error) => outcomes.push(TerminalStartOutcome {
                terminal_configuration_id: terminal.id.clone(),
                session_id: None,
                started: false,
                error: Some(error),
            }),
        }
    }

    let requested = prepared.len() + outcomes.len();
    let stagger = std::time::Duration::from_millis(policy.startup_delay_ms as u64);

    // Parallel spawns concurrently and waits for all of them; sequential waits
    // only until each reaches Running or Failed, never until it exits. Either
    // way a pane's failure is its own and the others keep going.
    let results: Vec<(
        String,
        String,
        Result<session::RuntimeSessionRecord, String>,
    )> = if policy.startup_mode == workspaces::StartupMode::Parallel {
        std::thread::scope(|scope| {
            let handles: Vec<_> = prepared
                .into_iter()
                .enumerate()
                .map(|(index, (launch, terminal_id))| {
                    let app = app.clone();
                    let manager = std::sync::Arc::clone(&manager);
                    scope.spawn(move || {
                        // A small stagger so eight CLIs do not all start in
                        // the same millisecond.
                        if !stagger.is_zero() {
                            std::thread::sleep(stagger * index as u32);
                        }
                        let outcome = manager.start_session(
                            &launch.plan,
                            launch.request,
                            session_events(&app),
                        );
                        (launch.run_id, terminal_id, outcome)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect()
        })
    } else {
        prepared
            .into_iter()
            .map(|(launch, terminal_id)| {
                let outcome =
                    manager.start_session(&launch.plan, launch.request, session_events(&app));
                if !stagger.is_zero() {
                    std::thread::sleep(stagger);
                }
                (launch.run_id, terminal_id, outcome)
            })
            .collect()
    };

    for (run_id, terminal_id, outcome) in results {
        record_launch_outcome(&app, &run_id, &outcome);
        outcomes.push(match outcome {
            Ok(record) => TerminalStartOutcome {
                terminal_configuration_id: terminal_id,
                session_id: Some(record.id),
                started: true,
                error: None,
            },
            Err(error) => TerminalStartOutcome {
                terminal_configuration_id: terminal_id,
                session_id: None,
                started: false,
                error: Some(error),
            },
        });
    }

    outcomes.sort_by(|a, b| {
        a.terminal_configuration_id
            .cmp(&b.terminal_configuration_id)
    });
    let started = outcomes.iter().filter(|outcome| outcome.started).count();

    Ok(WorkspaceStartSummary {
        workspace_configuration_id: workspace_configuration_id.to_string(),
        requested,
        started,
        failed: requested - started,
        skipped_unassigned,
        outcomes,
    })
}

/// Starts exactly one assigned pane of a saved workspace.
///
/// The remote (phone) path to a single terminal. It reuses the same
/// resolution, capacity policy and lifecycle lock as `launch_workspace_sessions`
/// so a pane started from a phone is indistinguishable from one started by a
/// click on the desktop. A pane that is already live is reported as such
/// rather than started twice; an unassigned pane is refused, never launched
/// with some default runtime.
fn launch_workspace_terminal_session(
    app: AppHandle,
    workspace_configuration_id: &str,
    terminal_configuration_id: &str,
    columns: u16,
    rows: u16,
) -> Result<TerminalStartOutcome, String> {
    let _lifecycle = SWARM_LIFECYCLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let manager = session_manager(&app);

    let workspace = load_workspace(&app)?;
    let configuration = workspace
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == workspace_configuration_id)
        .cloned()
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;
    ensure_workspace_execution_allowed(&workspace, workspace_configuration_id)?;

    let terminal = configuration
        .terminals
        .iter()
        .find(|terminal| terminal.id == terminal_configuration_id)
        .cloned()
        .ok_or_else(|| "That terminal pane is no longer saved.".to_string())?;
    let runtime_id = terminal
        .runtime_id
        .clone()
        .ok_or_else(|| "That pane has no runtime assigned.".to_string())?;

    if let Some(existing) = manager.session_for_terminal(&terminal.id) {
        return Ok(TerminalStartOutcome {
            terminal_configuration_id: terminal.id,
            session_id: Some(existing.id),
            started: false,
            error: Some("already running".to_string()),
        });
    }

    let request = session::SessionRequest {
        agent_role: records::AgentRole::Builder,
        workspace_configuration_id: Some(configuration.id.clone()),
        terminal_configuration_id: Some(terminal.id.clone()),
        columns,
        rows,
        maximum_concurrent: configuration.concurrency.maximum_concurrent_sessions,
        ..Default::default()
    };
    let pane_dir = terminal.working_dir.as_deref().map(PathBuf::from);
    // A resolution failure is this pane's own outcome, reported the same way
    // the multi-pane path reports it, so the phone sees the reason rather
    // than a generic "unavailable".
    let prepared = match prepare_launch_in(
        &app,
        &configuration.project_id,
        &runtime_id,
        Path::new(""),
        pane_dir.as_deref(),
        request,
        &[],
    ) {
        Ok(prepared) => prepared,
        Err(error) => {
            return Ok(TerminalStartOutcome {
                terminal_configuration_id: terminal.id,
                session_id: None,
                started: false,
                error: Some(error),
            })
        }
    };
    let outcome = manager.start_session(&prepared.plan, prepared.request, session_events(&app));
    record_launch_outcome(&app, &prepared.run_id, &outcome);
    Ok(match outcome {
        Ok(record) => TerminalStartOutcome {
            terminal_configuration_id: terminal.id,
            session_id: Some(record.id),
            started: true,
            error: None,
        },
        Err(error) => TerminalStartOutcome {
            terminal_configuration_id: terminal.id,
            session_id: None,
            started: false,
            error: Some(error),
        },
    })
}

/// Stops every live session of one saved workspace on one shared grace period.
#[tauri::command]
async fn stop_workspace_sessions(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let manager = session_manager(&app);
        let events = session_events(&app);
        manager.stop_workspace_sessions(&workspace_configuration_id, &events)
    })
    .await
    .map_err(|error| format!("The sessions could not be stopped: {error}"))
}

/// Stops every live session in the app. The status bar's Kill All.
///
/// Undo is the renderer's toast, not a delay here: a stop the user has asked
/// for happens now. What the toast restores is the *panes*, which is a restart
/// through the ordinary start path — there is no half-killed process to revive.
#[tauri::command]
async fn stop_all_sessions(app: AppHandle) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let manager = session_manager(&app);
        let events = session_events(&app);
        manager.stop_all_live_sessions(&events)
    })
    .await
    .map_err(|error| format!("The sessions could not be stopped: {error}"))
}

/// CPU and memory for every session that still owns a process.
///
/// Polled by the status bar — 2s while its popover is open, 10s while it is
/// collapsed — so it must stay cheap and must never fail loudly: a status bar
/// that throws is worse than one that is briefly empty.
#[tauri::command]
fn session_resources(app: AppHandle) -> resources::ResourceReport {
    let pids = session_manager(&app).live_process_ids();
    app.state::<resources::ResourceSampler>().sample(&pids)
}

/// One provider's newest quota reading, or nothing when it publishes none.
///
/// What a window asks on mount, and the backstop the status bar falls back on.
/// The readings that arrive while someone is watching come the other way, as
/// `USAGE_EVENT`. `None` is an ordinary answer, not a failure: most providers
/// keep their limits in memory and write nothing to disk, and the meter says so
/// rather than inventing a percentage.
///
/// Off the main thread because it reads session logs, and a status bar poll
/// must never be something the window waits on.
#[tauri::command]
async fn provider_usage(provider_id: String) -> Option<usage::UsageSample> {
    tauri::async_runtime::spawn_blocking(move || usage::provider_usage(&provider_id))
        .await
        .ok()
        .flatten()
}

/// Reads token totals from the local histories written by installed CLI
/// providers. The scan is read-only and runs off the UI thread because a
/// provider's history can contain years of sessions.
#[tauri::command]
async fn token_activity() -> Result<token_activity::TokenActivitySnapshot, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let runtimes = runtime::detect_all();
        token_activity::collect(&runtimes)
    })
    .await
    .map_err(|error| format!("Token activity scan did not complete: {error}"))
}

/// A provider's quota, pushed the moment that provider wrote it down.
const USAGE_EVENT: &str = "usage-update";

/// How often the watcher asks whether a provider's source has moved.
///
/// A `stat` per provider, so the tick is affordable at a cadence that reads as
/// immediate. The reading itself is only parsed when the stamp changes.
const USAGE_WATCH_TICK_MS: u64 = 1_000;

/// Set on exit so the watcher stops instead of outliving the app.
static USAGE_WATCH_EXIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One provider's new reading, on its way to every window's status bar.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct UsageUpdate {
    provider_id: String,
    /// The reading, or `None` when the source stopped yielding one — an
    /// account with no quota block, say. The meter shows its reason, never 0%.
    sample: Option<usage::UsageSample>,
}

/// Pushes each provider's quota to the status bar as the provider records it.
///
/// The alternative is a timer in the renderer, and a timer is wrong here for a
/// specific reason: the number moves *because* of what the person is watching.
/// A run finishes, the window it ate is gone, and a bar that finds out up to a
/// minute later is a bar that was wrong at the only moment it was being read.
///
/// Nothing here is on a critical path. A tick that fails to stat, an emit to a
/// window that has closed, a provider with no source at all — each costs this
/// loop nothing but the next tick, and the renderer's own poll still stands
/// behind it.
fn watch_provider_usage(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut watched: Vec<WatchedSource> = usage::WATCHED_PROVIDERS
            .into_iter()
            .map(WatchedSource::seeded)
            .collect();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(USAGE_WATCH_TICK_MS));
            if USAGE_WATCH_EXIT.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            for source in watched.iter_mut() {
                if let Some(sample) = source.moved() {
                    let _ = app.emit(
                        USAGE_EVENT,
                        UsageUpdate {
                            provider_id: source.provider_id.to_string(),
                            sample,
                        },
                    );
                }
            }
        }
    });
}

/// What the watcher remembers about one provider between ticks.
struct WatchedSource {
    provider_id: &'static str,
    /// The file as it last looked. Decides whether to parse.
    stamp: Option<usage::SourceStamp>,
    /// The windows last pushed. Decides whether to send.
    windows: Option<Vec<usage::UsageWindow>>,
}

impl WatchedSource {
    /// One provider as it stands right now.
    ///
    /// Read before the first tick so a reading already on disk at startup is
    /// not announced as news — each window asks for that one itself on mount.
    fn seeded(provider_id: &'static str) -> Self {
        Self {
            provider_id,
            stamp: usage::source_stamp(provider_id),
            windows: usage::provider_usage(provider_id).map(|sample| sample.windows),
        }
    }

    /// The new reading, when there is one worth sending.
    ///
    /// Two gates, and each earns its place. The stamp keeps the tick down to a
    /// `stat` in the ordinary case, where nothing has been written. The windows
    /// keep the *push* down to the moments a number actually moved: Claude
    /// Code's status line runs about once a second for as long as a pane is
    /// open, rewriting the same percentages with a fresh timestamp, and a bar
    /// re-rendered every second to say what it already said is a bar wearing
    /// out its welcome. How old the reading is stays the poll's business.
    fn moved(&mut self) -> Option<Option<usage::UsageSample>> {
        let provider_id = self.provider_id;
        self.advance(usage::source_stamp(provider_id), || {
            usage::provider_usage(provider_id)
        })
    }

    /// The decision itself, apart from where the two facts came from.
    ///
    /// Split out because the interesting cases cannot be staged in a test
    /// otherwise: they need a Claude Code pane rewriting a file in this user's
    /// real data folder, which is the one thing a test must not go near.
    fn advance(
        &mut self,
        stamp: Option<usage::SourceStamp>,
        read: impl FnOnce() -> Option<usage::UsageSample>,
    ) -> Option<Option<usage::UsageSample>> {
        if stamp == self.stamp {
            return None;
        }
        self.stamp = stamp;

        let sample = read();
        let windows = sample.as_ref().map(|sample| sample.windows.clone());
        if windows == self.windows {
            return None;
        }
        self.windows = windows;
        Some(sample)
    }
}

/// Newest session of every saved pane, including finished scrollback.
#[tauri::command]
fn workspace_sessions(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Vec<session::RuntimeSessionRecord> {
    session_manager(&app).sessions_in_workspace(&workspace_configuration_id)
}

/* --- manager ---
 *
 * The renderer names a workspace, a request, or an assignment. It never names
 * an executable, an argument, a session or a piece of prompt text at dispatch:
 * every one of those is looked up here from what was saved and approved.
 */

/// How long a CLI must be quiet, after printing something, before FlagForge AI
/// treats it as ready for typed input. Never the only gate — the user can
/// always send the assignment themselves.
const CLI_QUIET_MS: u64 = 1_500;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManagerState {
    request: Option<manager::ManagerRequest>,
    graph: Option<manager::ManagerTaskGraph>,
    dispatches: Vec<manager::PromptDispatchRecord>,
    events: Vec<manager::ManagerEventRecord>,
    capacity: manager::WorkspaceCapacity,
    /// Per task id, so the UI never has to guess why something is waiting.
    dispatch_status: std::collections::BTreeMap<String, manager::PromptDispatchStatus>,
    blocked_reasons: std::collections::BTreeMap<String, String>,
    /// What each agent said it did. Shown as a claim, never as a result.
    reports: std::collections::BTreeMap<String, verify::AgentCompletionReport>,
    /// What was really checked, per assignment.
    verifications: std::collections::BTreeMap<String, Vec<verify::VerificationResult>>,
}

fn configuration_for(
    workspace: &records::Workspace,
    id: &str,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    workspace
        .workspace_configurations
        .iter()
        .find(|configuration| configuration.id == id)
        .cloned()
        .ok_or_else(|| "That workspace is not saved.".to_string())
}

fn ensure_workspace_execution_allowed(
    workspace: &records::Workspace,
    workspace_configuration_id: &str,
) -> Result<(), String> {
    let configuration = configuration_for(workspace, workspace_configuration_id)?;
    if !workspaces::supports_worker_execution(configuration.product_mode) {
        return Err(
            "ProofSwarm uses its dedicated isolated launch pipeline. This ProofSpace execution command rejects ProofSwarm ownership."
                .to_string(),
        );
    }
    Ok(())
}

fn ensure_request_execution_allowed(
    workspace: &records::Workspace,
    request: &manager::ManagerRequest,
) -> Result<(), String> {
    ensure_workspace_execution_allowed(workspace, &request.workspace_configuration_id)
}

fn capacity_now(
    app: &AppHandle,
    configuration: &workspaces::WorkspaceConfiguration,
) -> manager::WorkspaceCapacity {
    capacity_with(app, configuration, &runtime::detect_all())
}

/// Capacity against a detection the caller already has.
///
/// `detect_all` shells out once per known agent — twelve subprocesses, about
/// half a second — and a caller that asked per piece was paying that several
/// times over. This is the same answer from the same instant, which is if
/// anything more consistent than separate probes taken a second apart.
fn capacity_with<R: tauri::Runtime>(
    app: &AppHandle<R>,
    configuration: &workspaces::WorkspaceConfiguration,
    runtimes: &[runtime::RuntimeDetection],
) -> manager::WorkspaceCapacity {
    let busy: Vec<String> = session_manager(app)
        .live_in_workspace(&configuration.id)
        .into_iter()
        .filter_map(|record| record.terminal_configuration_id)
        .collect();
    manager::capacity_for(configuration, runtimes, &busy)
}

/// What the Manager screen shows before anything is planned.
#[tauri::command]
fn manager_capacity(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<manager::WorkspaceCapacity, String> {
    let workspace = load_workspace(&app)?;
    let configuration = configuration_for(&workspace, &workspace_configuration_id)?;
    Ok(capacity_now(&app, &configuration))
}

/// Builds a team plan and saves it as a proposal. Starts nothing and spends
/// nothing: the plan is deterministic, and no model is called to produce it.
#[tauri::command]
fn build_manager_plan(
    app: AppHandle,
    workspace_configuration_id: String,
    user_request: String,
    constraints: manager::ManagerConstraints,
    maximum_agents: Option<usize>,
    budget_preference: manager::BudgetPreference,
) -> Result<manager::ManagerProposal, String> {
    let trimmed = user_request.trim().to_string();
    if trimmed.len() < 12 {
        return Err("Describe the outcome you want in a little more detail.".to_string());
    }
    if trimmed.len() > task::MAX_PROMPT_CHARS {
        return Err(format!(
            "That request is {} characters. The limit is {}.",
            trimmed.len(),
            task::MAX_PROMPT_CHARS
        ));
    }

    let workspace = load_workspace(&app)?;
    let configuration = configuration_for(&workspace, &workspace_configuration_id)?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == configuration.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;

    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(&root, &trimmed, &ContextLimits::default());
    let classification = classify::classify(&trimmed, &context);
    let estimated = classify::estimate_context_size(&trimmed, &context);
    let capacity = capacity_now(&app, &configuration);

    let request = manager::ManagerRequest {
        id: format!("mgr_{}", store::now_millis()),
        workspace_configuration_id: configuration.id.clone(),
        project_id: project.id.clone(),
        user_request: trimmed,
        created_at: store::now_millis(),
        updated_at: store::now_millis(),
        status: manager::ManagerRequestStatus::Analyzing,
        constraints,
        maximum_agents,
        user_budget_preference: budget_preference,
        shared_folder_acknowledged: false,
        approved_at: None,
    };

    let refinement = refine_for(&workspace, &request, &classification, &context);
    let proposal = manager::propose(
        &request,
        &classification,
        &refinement,
        &context,
        &configuration,
        &capacity,
        &manager::RoutingPolicy::default(),
        estimated,
    );

    let saved = proposal.clone();
    let asked = refinement.clarification_questions.clone();
    with_workspace(&app, |workspace| {
        // One live proposal per saved workspace: a new plan replaces the last
        // one that was never approved, rather than piling up.
        workspace.manager_requests.retain(|entry| {
            entry.workspace_configuration_id != configuration.id
                || !matches!(
                    entry.status,
                    manager::ManagerRequestStatus::Draft
                        | manager::ManagerRequestStatus::Analyzing
                        | manager::ManagerRequestStatus::Proposed
                )
        });
        workspace.manager_requests.push(saved.request.clone());
        store_graph(workspace, saved.graph.clone());
        // Ids are derived from the request, so re-planning replaces a question
        // rather than stacking a second copy of it.
        for question in &asked {
            workspace
                .manager_clarifications
                .retain(|entry| entry.id != question.id);
            workspace.manager_clarifications.push(question.clone());
        }
        for (index, (event_type, message)) in [
            (
                manager::ManagerEventType::ManagerRequestCreated,
                "Request received.".to_string(),
            ),
            (
                manager::ManagerEventType::ProjectAnalysisCompleted,
                format!(
                    "Project analysed: {} relevant files considered.",
                    context.relevant_files.len()
                ),
            ),
            (
                manager::ManagerEventType::TeamSizeSelected,
                format!("{} agents selected.", saved.team.recommended_agent_count),
            ),
            (
                manager::ManagerEventType::TaskGraphCreated,
                format!("{} assignments planned.", saved.graph.tasks.len()),
            ),
            (
                manager::ManagerEventType::PromptsGenerated,
                "Prompts written for every assignment.".to_string(),
            ),
            (
                manager::ManagerEventType::PromptQualityChecked,
                "Every prompt met the minimum quality bar.".to_string(),
            ),
            (
                manager::ManagerEventType::RoutingCompleted,
                "Runtime and model recommended for every assignment.".to_string(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            workspace.manager_events.push(manager::event(
                &saved.request.id,
                None,
                event_type,
                message,
                index,
            ));
        }
        Ok(())
    })?;

    Ok(proposal)
}

/// What the user may change on one assignment before approving it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManagerTaskEdit {
    prompt: Option<String>,
    runtime_id: Option<String>,
    model_tier: Option<classify::ModelTier>,
    reasoning_level: Option<models::ReasoningLevel>,
    terminal_configuration_id: Option<String>,
}

/// Everything FlagForge AI made of one request, built the same way everywhere.
///
/// The only place a refinement is created, so a plan, a retry and a fallback
/// can never disagree about what the request meant or which files it wants.
/// Whether this request is still waiting on an answer the Manager needs.
fn blocking_questions_open(workspace: &records::Workspace, request_id: &str) -> bool {
    workspace
        .manager_clarifications
        .iter()
        .any(|entry| entry.request_id == request_id && entry.blocking && !entry.is_answered())
}

fn refine_for(
    workspace: &records::Workspace,
    request: &manager::ManagerRequest,
    classification: &classify::TaskClassification,
    context: &ProjectContext,
) -> refine::PromptRefinementResult {
    let answers: Vec<refine::ClarificationQuestion> = workspace
        .manager_clarifications
        .iter()
        .filter(|entry| entry.request_id == request.id)
        .cloned()
        .collect();
    refine::refine(
        &request.user_request,
        classification,
        context,
        &request.constraints.protected_paths,
        &conversation::conversation_id(&request.workspace_configuration_id),
        &request.id,
        &answers,
    )
}

fn load_plan(
    workspace: &records::Workspace,
    request_id: &str,
) -> Result<(manager::ManagerRequest, manager::ManagerTaskGraph), String> {
    let request = workspace
        .manager_requests
        .iter()
        .find(|entry| entry.id == request_id)
        .cloned()
        .ok_or_else(|| "That plan is no longer saved.".to_string())?;
    let graph = workspace
        .manager_task_graphs
        .iter()
        .find(|entry| entry.manager_request_id == request_id)
        .cloned()
        .ok_or_else(|| "That plan has no assignments.".to_string())?;
    Ok((request, graph))
}

/// The assignments a dependent may actually be released by.
///
/// Computed from records rather than from task status alone, because "its
/// process exited" is the one thing that must never unblock anything. What
/// counts is the approved policy: verified, or reported-and-checked, or a
/// person having said to move on.
fn satisfied_dependencies(
    workspace: &records::Workspace,
    graph: &manager::ManagerTaskGraph,
) -> std::collections::BTreeSet<String> {
    graph
        .tasks
        .iter()
        .filter(|task| {
            let (report, results) = records::assignment_outcome(workspace, &task.id);
            let owned: Vec<verify::VerificationResult> = results.into_iter().cloned().collect();
            manager::dependency_satisfied(
                task.status,
                // A report *record* exists, which means FlagForge AI watched the
                // implementation phase end and wrote down what it could read.
                // Whether that report said anything useful is a separate
                // question, and not one that should strand the whole plan: a
                // TUI whose closing summary does not parse is common, and the
                // checks below are what the dependent really waits on.
                report.is_some(),
                verify::verification_settled(&owned),
                false,
            )
        })
        .map(|task| task.id.clone())
        .collect()
}

fn store_graph(workspace: &mut records::Workspace, graph: manager::ManagerTaskGraph) {
    let request = workspace
        .manager_requests
        .iter()
        .find(|entry| entry.id == graph.manager_request_id)
        .cloned();
    let is_swarm = request.as_ref().is_some_and(|request| {
        workspace
            .workspace_configurations
            .iter()
            .any(|configuration| {
                configuration.id == request.workspace_configuration_id
                    && configuration.product_mode == workspaces::ProductMode::ProofSwarm
            })
    });
    let graph_changed = workspace
        .manager_task_graphs
        .iter()
        .find(|entry| entry.manager_request_id == graph.manager_request_id)
        != Some(&graph);

    workspace
        .manager_task_graphs
        .retain(|entry| entry.manager_request_id != graph.manager_request_id);
    workspace.manager_task_graphs.push(graph.clone());

    if is_swarm && graph_changed {
        let request = request.expect("a ProofSwarm graph always has a request");
        let version = workspace
            .swarm_proposals
            .iter()
            .filter(|entry| entry.workspace_configuration_id == request.workspace_configuration_id)
            .map(|entry| entry.version)
            .max()
            .unwrap_or(0)
            + 1;
        for previous in workspace.swarm_proposals.iter_mut().filter(|entry| {
            entry.workspace_configuration_id == request.workspace_configuration_id
                && entry.status == manager::SwarmProposalStatus::Proposed
        }) {
            previous.status = manager::SwarmProposalStatus::Cancelled;
        }
        workspace
            .swarm_proposals
            .push(manager::SwarmProposalRecord {
                id: format!("swp_{}_{}", request.workspace_configuration_id, version),
                workspace_configuration_id: request.workspace_configuration_id.clone(),
                manager_request_id: request.id.clone(),
                version,
                status: manager::SwarmProposalStatus::Proposed,
                request,
                graph,
                created_at: store::now_millis(),
                approved_at: None,
            });
    }
}

/// Applies one edit and revalidates everything it could have broken.
#[tauri::command]
fn update_manager_task(
    app: AppHandle,
    request_id: String,
    task_id: String,
    edit: ManagerTaskEdit,
) -> Result<manager::ManagerTaskGraph, String> {
    with_workspace(&app, |workspace| {
        let (request, mut graph) = load_plan(workspace, &request_id)?;
        if request.status != manager::ManagerRequestStatus::Proposed {
            return Err("This plan can no longer be edited.".to_string());
        }
        let configuration = configuration_for(workspace, &request.workspace_configuration_id)?;
        let ready: Vec<String> = runtime::detect_all()
            .into_iter()
            .filter(|entry| entry.readiness == runtime::RuntimeReadiness::Ready)
            .map(|entry| entry.runtime_id)
            .collect();

        let position = graph
            .tasks
            .iter()
            .position(|task| task.id == task_id)
            .ok_or_else(|| "That assignment is not part of this plan.".to_string())?;

        if let Some(runtime_id) = edit.runtime_id {
            if !ready.contains(&runtime_id) {
                return Err("That runtime is not ready to launch.".to_string());
            }
            graph.tasks[position].routing.selected_runtime_id = runtime_id.clone();
            graph.tasks[position].routing.selected_runtime_reason =
                "You chose this runtime.".to_string();
            graph.tasks[position].model.runtime_id = runtime_id;
            // The recommendation has to follow the runtime it now runs on.
            let tier = graph.tasks[position].model.selected_model_tier;
            let entry = models::model_for_tier(&graph.tasks[position].model.runtime_id, tier);
            graph.tasks[position].model.recommended_model_id =
                entry.as_ref().map(|entry| entry.stable_model_id.clone());
            if !entry.is_some_and(|entry| entry.supports_reasoning_level) {
                graph.tasks[position].model.selected_reasoning_level = None;
            }
        }
        if let Some(tier) = edit.model_tier {
            graph.tasks[position].model.selected_model_tier = tier;
            let runtime_id = graph.tasks[position].model.runtime_id.clone();
            graph.tasks[position].model.recommended_model_id =
                models::model_for_tier(&runtime_id, tier).map(|entry| entry.stable_model_id);
            graph.tasks[position]
                .model
                .reasons
                .push("You chose this tier.".to_string());
        }
        if let Some(level) = edit.reasoning_level {
            let runtime_id = graph.tasks[position].model.runtime_id.clone();
            let tier = graph.tasks[position].model.selected_model_tier;
            let supported = models::model_for_tier(&runtime_id, tier)
                .is_some_and(|entry| entry.supported_reasoning_levels.contains(&level));
            if !supported {
                return Err(
                    "That runtime does not document a reasoning control FlagForge AI can use."
                        .to_string(),
                );
            }
            graph.tasks[position].model.selected_reasoning_level = Some(level);
        }
        if let Some(terminal) = edit.terminal_configuration_id {
            let owned = configuration
                .terminals
                .iter()
                .any(|entry| entry.id == terminal);
            if !owned {
                return Err("That terminal is not in this workspace.".to_string());
            }
            let taken = graph.tasks.iter().enumerate().any(|(other, task)| {
                other != position
                    && task.assigned_terminal_configuration_id.as_deref() == Some(&terminal)
            });
            if taken {
                return Err("Another assignment already has that terminal.".to_string());
            }
            graph.tasks[position].assigned_terminal_configuration_id = Some(terminal);
        }
        if let Some(prompt) = edit.prompt {
            // A prompt the user rewrote is checked exactly like a generated one,
            // and completed rather than replaced when something is missing.
            let quality = manager::check_prompt(&prompt);
            let (text, notes) = if quality.is_dispatchable() {
                (prompt, Vec::new())
            } else {
                manager::repair_prompt(&prompt, &graph.tasks[position])
            };
            graph.tasks[position].generated_prompt = text;
            graph.tasks[position].prompt_version += 1;
            graph.tasks[position].prompt_quality =
                manager::check_prompt(&graph.tasks[position].generated_prompt);
            for note in notes {
                graph.tasks[position].model.launch_notes.push(note);
            }
        }

        store_graph(workspace, graph.clone());
        Ok(graph)
    })
}

/// Removes one agent and repairs whatever depended on it.
#[tauri::command]
fn remove_manager_task(
    app: AppHandle,
    request_id: String,
    task_id: String,
) -> Result<manager::ManagerTaskGraph, String> {
    with_workspace(&app, |workspace| {
        let (request, mut graph) = load_plan(workspace, &request_id)?;
        if request.status != manager::ManagerRequestStatus::Proposed {
            return Err("This plan can no longer be edited.".to_string());
        }
        if graph.tasks.len() <= 1 {
            return Err("A plan needs at least one agent.".to_string());
        }

        graph.tasks.retain(|task| task.id != task_id);
        // A dependency on a removed agent would block its dependents forever.
        for task in &mut graph.tasks {
            task.dependencies
                .retain(|dependency| *dependency != task_id);
            if task.dependencies.is_empty()
                && task.status == manager::ManagerTaskStatus::WaitingForDependency
            {
                task.status = manager::ManagerTaskStatus::Ready;
            }
        }
        graph
            .criterion_assignments
            .retain(|entry| entry.manager_task_id != task_id);
        for entry in &mut graph.criterion_assignments {
            if entry.verification_agent_task_id.as_deref() == Some(task_id.as_str()) {
                entry.verification_agent_task_id = None;
            }
        }

        store_graph(workspace, graph.clone());
        Ok(graph)
    })
}

/// Approves a plan. Still starts nothing: the launch is a separate, per-agent
/// step, so approval and spending stay two different clicks.
#[tauri::command]
fn approve_manager_plan(
    app: AppHandle,
    request_id: String,
    shared_folder_acknowledged: bool,
) -> Result<manager::ManagerRequest, String> {
    {
        let workspace = load_workspace(&app)?;
        let (request, _) = load_plan(&workspace, &request_id)?;
        ensure_request_execution_allowed(&workspace, &request)?;
    }
    // Approval is where the workspace really gains its panes. Doing it here
    // rather than at the first dispatch is what makes "every worker has a
    // visible terminal" true the moment the user says yes: the Terminals tab
    // fills in immediately, and a plan that needs a pane the workspace does not
    // have is no longer unapprovable.
    //
    // It is also the last honest moment to refuse. Allocation returns a
    // capacity problem rather than starting half a plan, and that error comes
    // back before anything is marked approved.
    {
        let workspace = load_workspace(&app)?;
        let (request, _) = load_plan(&workspace, &request_id)?;
        if request.status == manager::ManagerRequestStatus::Proposed {
            allocate_worker_terminals(&app, &request_id, true)?;
        }
    }

    with_workspace(&app, |workspace| {
        let (mut request, graph) = load_plan(workspace, &request_id)?;
        if request.status != manager::ManagerRequestStatus::Proposed {
            return Err("This plan has already been decided.".to_string());
        }

        if blocking_questions_open(workspace, &request_id) {
            return Err(
                "Answer the Manager's question first — it changes what would be built.".to_string(),
            );
        }
        let problems = manager::validate_graph(&graph);
        if !problems.is_empty() {
            return Err(problems.join(" "));
        }
        if graph.requires_shared_folder_acknowledgement && !shared_folder_acknowledged {
            return Err(
                "Several agents will write in the same folder. Accept that before launching."
                    .to_string(),
            );
        }

        request.status = manager::ManagerRequestStatus::Approved;
        request.shared_folder_acknowledged = shared_folder_acknowledged;
        request.approved_at = Some(store::now_millis());
        request.updated_at = store::now_millis();

        workspace
            .manager_requests
            .retain(|entry| entry.id != request_id);
        workspace.manager_requests.push(request.clone());
        workspace.manager_events.push(manager::event(
            &request_id,
            None,
            manager::ManagerEventType::UserApproved,
            format!("Approved: {} agents will start.", graph.tasks.len()),
            0,
        ));
        Ok(request)
    })
}

pub(crate) fn remote_approve_manager_plan(
    app: AppHandle,
    request_id: String,
    shared_folder_acknowledged: bool,
) -> Result<manager::ManagerRequest, String> {
    approve_manager_plan(app, request_id, shared_folder_acknowledged)
}

#[tauri::command]
fn cancel_manager_request(app: AppHandle, request_id: String) -> Result<(), String> {
    with_workspace(&app, |workspace| {
        let Some(request) = workspace
            .manager_requests
            .iter_mut()
            .find(|entry| entry.id == request_id)
        else {
            return Ok(());
        };
        request.status = manager::ManagerRequestStatus::Cancelled;
        request.updated_at = store::now_millis();
        workspace.manager_events.push(manager::event(
            &request_id,
            None,
            manager::ManagerEventType::ManagerCancelled,
            "Plan cancelled. Nothing further will be sent.".to_string(),
            0,
        ));
        Ok(())
    })
}

pub(crate) fn remote_cancel_manager_request(
    app: AppHandle,
    request_id: String,
) -> Result<(), String> {
    cancel_manager_request(app, request_id)
}

/// Starts the session for exactly one approved assignment, with the flags its
/// stored model decision resolves to. No other terminal is touched.
#[tauri::command]
async fn launch_manager_agent(
    app: AppHandle,
    request_id: String,
    task_id: String,
) -> Result<session::RuntimeSessionRecord, String> {
    let (request, task) = {
        let workspace = load_workspace(&app)?;
        let (request, graph) = load_plan(&workspace, &request_id)?;
        ensure_request_execution_allowed(&workspace, &request)?;
        let task = graph
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .cloned()
            .ok_or_else(|| "That assignment is not part of this plan.".to_string())?;
        (request, task)
    };

    if !matches!(
        request.status,
        manager::ManagerRequestStatus::Approved
            | manager::ManagerRequestStatus::Dispatching
            | manager::ManagerRequestStatus::Running
    ) {
        return Err("This plan has not been approved yet.".to_string());
    }
    let terminal = task
        .assigned_terminal_configuration_id
        .clone()
        .ok_or_else(|| "That assignment has no terminal.".to_string())?;

    // Flags are built here from the stored decision. The renderer supplied a
    // task id and nothing else.
    let flags = models::launch_flags(
        &task.routing.selected_runtime_id,
        task.model.recommended_model_id.as_deref(),
        task.model.selected_reasoning_level,
    );

    let maximum = workspace_capacity(&app, &request.workspace_configuration_id)?;
    let dir_for_pane = pane_working_dir(
        &app,
        Some(&request.workspace_configuration_id),
        Some(&terminal),
    );
    let launch = prepare_launch_in(
        &app,
        &request.project_id,
        &task.routing.selected_runtime_id,
        Path::new(""),
        dir_for_pane.as_deref(),
        session::SessionRequest {
            agent_role: records::AgentRole::Builder,
            workspace_configuration_id: Some(request.workspace_configuration_id.clone()),
            terminal_configuration_id: Some(terminal.clone()),
            columns: 80,
            rows: 24,
            maximum_concurrent: maximum,
            // A worker's bytes still go to its own terminal, and still go
            // nowhere near disk. The bounded in-memory copy exists for two
            // things FlagForge AI cannot do honestly without it: notice that the
            // CLI is sitting on a permission prompt rather than working, and
            // read the closing report the assignment asked the agent to write.
            // Everything taken from it is scrubbed before it is stored.
            capture_output: true,
            ..session::SessionRequest::default()
        },
        &flags.args,
    )?;

    let started = {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let manager = session_manager(&app);
            let events = session_events(&app);
            manager.start_session(&launch.plan, launch.request, events)
        })
        .await
        .map_err(|error| format!("The session could not be started: {error}"))?
    };

    let record = match started {
        Ok(record) => record,
        Err(error) => {
            let _ = with_workspace(&app, |workspace| {
                workspace.manager_events.push(manager::event(
                    &request_id,
                    Some(&task_id),
                    manager::ManagerEventType::AssignmentFailed,
                    format!("The session could not start: {error}"),
                    0,
                ));
                Ok(())
            });
            return Err(error);
        }
    };

    // Only what was really put on the command line is recorded as confirmed.
    with_workspace(&app, |workspace| {
        let (_, mut graph) = load_plan(workspace, &request_id)?;
        if let Some(entry) = graph.tasks.iter_mut().find(|entry| entry.id == task_id) {
            entry.model.confirmed_model_id = flags.confirmed_model_id.clone();
            entry.model.confirmed_reasoning_level = flags.confirmed_reasoning_level;
            entry.model.launch_notes = flags.notes.clone();
            entry.status = manager::ManagerTaskStatus::Running;
        }
        store_graph(workspace, graph);

        if let Some(entry) = workspace
            .manager_requests
            .iter_mut()
            .find(|entry| entry.id == request_id)
        {
            entry.status = manager::ManagerRequestStatus::Dispatching;
            entry.updated_at = store::now_millis();
        }
        workspace
            .manager_dispatches
            .push(manager::PromptDispatchRecord {
                id: format!("dsp_{}", store::now_millis()),
                manager_request_id: request_id.clone(),
                manager_task_id: task_id.clone(),
                terminal_configuration_id: terminal,
                runtime_session_id: Some(record.id.clone()),
                prompt_version: task.prompt_version,
                status: manager::PromptDispatchStatus::StartingSession,
                created_at: store::now_millis(),
                dispatched_at: None,
                failure_summary: None,
                submit_status: execute::SubmitStatus::WaitingForCli,
                allocated_at: Some(store::now_millis()),
                launched_at: Some(store::now_millis()),
                ready_at: None,
                prompt_written_at: None,
                submitted_at: None,
                failure_code: None,
                terminal_created: false,
            });
        workspace.manager_events.push(manager::event(
            &request_id,
            Some(&task_id),
            manager::ManagerEventType::SessionStarted,
            format!("Session started in {}.", record.runtime_name),
            0,
        ));
        Ok(())
    })?;

    Ok(record)
}

/// Sends one approved assignment's prompt to its own session.
///
/// The prompt text is read from the saved assignment, never from the caller.
/// Ownership, dependencies, prompt quality, duplicate sends and CLI readiness
/// are all checked in `manager::dispatch_block` before a byte is written.
#[tauri::command]
fn dispatch_manager_prompt(
    app: AppHandle,
    request_id: String,
    task_id: String,
    user_confirmed_ready: bool,
) -> Result<manager::PromptDispatchRecord, String> {
    let workspace = load_workspace(&app)?;
    let (request, graph) = load_plan(&workspace, &request_id)?;
    ensure_request_execution_allowed(&workspace, &request)?;
    let task = graph
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .cloned()
        .ok_or_else(|| "That assignment is not part of this plan.".to_string())?;

    let manager_sessions = session_manager(&app);
    let live = task
        .assigned_terminal_configuration_id
        .as_deref()
        .and_then(|terminal| manager_sessions.session_for_terminal(terminal));

    let dispatched: Vec<u32> = workspace
        .manager_dispatches
        .iter()
        .filter(|entry| {
            entry.manager_request_id == request_id
                && entry.manager_task_id == task_id
                && entry.status == manager::PromptDispatchStatus::Dispatched
        })
        .map(|entry| entry.prompt_version)
        .collect();

    let settled = live
        .as_ref()
        .is_some_and(|record| manager_sessions.output_settled(&record.id, CLI_QUIET_MS));

    let context = manager::DispatchContext {
        request: &request,
        graph: &graph,
        task_id: &task_id,
        session_workspace_id: live
            .as_ref()
            .and_then(|record| record.workspace_configuration_id.as_deref()),
        session_terminal_id: live
            .as_ref()
            .and_then(|record| record.terminal_configuration_id.as_deref()),
        session_is_running: live.is_some(),
        cli_settled: settled,
        cli_awaiting_user: cli_awaiting_user(&app, live.as_ref().map(|record| record.id.as_str())),
        user_confirmed_ready,
        already_dispatched_versions: &dispatched,
        blocking_questions_open: blocking_questions_open(&workspace, &request_id),
        satisfied_dependencies: &satisfied_dependencies(&workspace, &graph),
    };

    if let Some(reason) = manager::dispatch_block(&context) {
        return Err(reason);
    }
    let session = live.ok_or_else(|| "That session is not running.".to_string())?;

    // Bracketed paste, then a separate Enter.
    //
    // This is the whole fix. Writing the prompt and a trailing `\r` in one go
    // put an eighty-line block into a TUI composer that read every newline —
    // including the last — as another line of text, so the prompt was written
    // perfectly and never sent. The paste brackets tell the composer this is
    // pasted content, and the Enter that follows on its own is the keystroke
    // that submits it. No other key is ever sent: a permission prompt is
    // answered by the person, not by FlagForge AI.
    let written_at = store::now_millis();
    let mut submit_status_now = execute::SubmitStatus::WritingPrompt;
    for step in execute::submission_steps(&task.routing.selected_runtime_id, &task.generated_prompt)
    {
        manager_sessions.write_input(&session.id, &step.bytes)?;
        submit_status_now = match step.label {
            "submitted" => execute::SubmitStatus::SubmissionSent,
            "prompt written" => execute::SubmitStatus::PromptWritten,
            _ => execute::SubmitStatus::WritingPrompt,
        };
        if step.settle_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(step.settle_ms));
        }
    }

    with_workspace(&app, |workspace| {
        let record = manager::PromptDispatchRecord {
            id: format!("dsp_{}", store::now_millis()),
            manager_request_id: request_id.clone(),
            manager_task_id: task_id.clone(),
            terminal_configuration_id: task
                .assigned_terminal_configuration_id
                .clone()
                .unwrap_or_default(),
            runtime_session_id: Some(session.id.clone()),
            prompt_version: task.prompt_version,
            status: manager::PromptDispatchStatus::Dispatched,
            created_at: store::now_millis(),
            dispatched_at: Some(store::now_millis()),
            failure_summary: None,
            submit_status: submit_status_now,
            allocated_at: None,
            launched_at: None,
            ready_at: Some(store::now_millis()),
            prompt_written_at: Some(written_at),
            submitted_at: Some(store::now_millis()),
            failure_code: None,
            terminal_created: false,
        };
        workspace.manager_dispatches.push(record.clone());
        workspace.manager_events.push(manager::event(
            &request_id,
            Some(&task_id),
            manager::ManagerEventType::PromptDispatched,
            "Assignment sent to its terminal.".to_string(),
            0,
        ));
        if let Some(entry) = workspace
            .manager_requests
            .iter_mut()
            .find(|entry| entry.id == request_id)
        {
            entry.status = manager::ManagerRequestStatus::Running;
            entry.updated_at = store::now_millis();
        }
        Ok(record)
    })
}

/// Everything the Manager screen shows after a plan exists.
#[tauri::command]
fn manager_state(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<ManagerState, String> {
    let workspace = load_workspace(&app)?;
    let configuration = configuration_for(&workspace, &workspace_configuration_id)?;
    let capacity = capacity_now(&app, &configuration);

    let request = workspace
        .manager_requests
        .iter()
        .filter(|entry| {
            entry.workspace_configuration_id == workspace_configuration_id
                && entry.status != manager::ManagerRequestStatus::Cancelled
        })
        .max_by_key(|entry| entry.updated_at)
        .cloned();

    let Some(request) = request else {
        return Ok(ManagerState {
            request: None,
            graph: None,
            dispatches: Vec::new(),
            events: Vec::new(),
            capacity,
            dispatch_status: Default::default(),
            blocked_reasons: Default::default(),
            reports: Default::default(),
            verifications: Default::default(),
        });
    };

    // A dependency that ended since the last look unblocks whatever waited on
    // it, and one that failed blocks it. Done here rather than in the UI, so
    // what is dispatchable is decided in one place.
    let graph = workspace
        .manager_task_graphs
        .iter()
        .find(|entry| entry.manager_request_id == request.id)
        .cloned()
        .map(|mut graph| {
            let satisfied = satisfied_dependencies(&workspace, &graph);
            let unblocked = manager::refresh_statuses(&mut graph, &satisfied);
            if !unblocked.is_empty() {
                let _ = with_workspace(&app, |workspace| {
                    for id in &unblocked {
                        workspace.manager_events.push(manager::event(
                            &graph.manager_request_id,
                            Some(id),
                            manager::ManagerEventType::DependencyUnblocked,
                            "Its prerequisite finished, so this assignment can be sent."
                                .to_string(),
                            0,
                        ));
                    }
                    store_graph(workspace, graph.clone());
                    Ok(())
                });
            }
            graph
        });

    let dispatches: Vec<manager::PromptDispatchRecord> = workspace
        .manager_dispatches
        .iter()
        .filter(|entry| entry.manager_request_id == request.id)
        .cloned()
        .collect();
    let mut events: Vec<manager::ManagerEventRecord> = workspace
        .manager_events
        .iter()
        .filter(|entry| entry.manager_request_id == request.id)
        .cloned()
        .collect();
    events.sort_by_key(|entry| entry.created_at);

    let mut dispatch_status = std::collections::BTreeMap::new();
    let mut blocked_reasons = std::collections::BTreeMap::new();
    if let Some(graph) = graph.as_ref() {
        let sessions = session_manager(&app);
        let satisfied = satisfied_dependencies(&workspace, graph);
        for task in &graph.tasks {
            let live = task
                .assigned_terminal_configuration_id
                .as_deref()
                .and_then(|terminal| sessions.session_for_terminal(terminal));
            let sent: Vec<u32> = dispatches
                .iter()
                .filter(|entry| {
                    entry.manager_task_id == task.id
                        && entry.status == manager::PromptDispatchStatus::Dispatched
                })
                .map(|entry| entry.prompt_version)
                .collect();
            let context = manager::DispatchContext {
                request: &request,
                graph,
                task_id: &task.id,
                session_workspace_id: live
                    .as_ref()
                    .and_then(|record| record.workspace_configuration_id.as_deref()),
                session_terminal_id: live
                    .as_ref()
                    .and_then(|record| record.terminal_configuration_id.as_deref()),
                session_is_running: live.is_some(),
                cli_settled: live
                    .as_ref()
                    .is_some_and(|record| sessions.output_settled(&record.id, CLI_QUIET_MS)),
                cli_awaiting_user: cli_awaiting_user(
                    &app,
                    live.as_ref().map(|record| record.id.as_str()),
                ),
                user_confirmed_ready: false,
                already_dispatched_versions: &sent,
                blocking_questions_open: blocking_questions_open(&workspace, &request.id),
                satisfied_dependencies: &satisfied,
            };
            dispatch_status.insert(task.id.clone(), manager::dispatch_status(&context));
            if let Some(reason) = manager::dispatch_block(&context) {
                blocked_reasons.insert(task.id.clone(), reason);
            }
        }
    }

    // The claim and the check, kept apart all the way to the screen.
    let mut reports = std::collections::BTreeMap::new();
    let mut verifications = std::collections::BTreeMap::new();
    for task in graph.iter().flat_map(|graph| graph.tasks.iter()) {
        let (report, results) = records::assignment_outcome(&workspace, &task.id);
        if let Some(report) = report {
            reports.insert(task.id.clone(), report.clone());
        }
        if !results.is_empty() {
            verifications.insert(
                task.id.clone(),
                results.into_iter().cloned().collect::<Vec<_>>(),
            );
        }
    }

    Ok(ManagerState {
        request: Some(request),
        graph,
        dispatches,
        events,
        capacity,
        dispatch_status,
        blocked_reasons,
        reports,
        verifications,
    })
}

/* --- the CLI Manager Brain ---
 *
 * One dedicated planning session per request. It is started with the whole
 * planning assignment already on its command line, so FlagForge AI never writes a
 * byte into it: the Manager session is the only session in the app that receives
 * no input at all. It cannot start a worker, and it cannot dispatch a prompt —
 * those go through `launch_manager_agent` and `dispatch_manager_prompt`, which
 * only ever read an approved, saved graph.
 */

/// How long a Manager session may run before FlagForge AI stops waiting. Bounded,
/// so a CLI that hangs on a login screen does not wait forever.
const BRAIN_TIMEOUT_MS: u64 = 10 * 60 * 1000;

/// Phrases either CLI prints when it cannot proceed without the user. Matched
/// only to *report* the state — FlagForge AI never answers one of these.
const AUTH_MARKERS: &[&str] = &[
    "please log in",
    "please run `claude login`",
    "claude login",
    "codex login",
    "not authenticated",
    "authentication required",
    "sign in to continue",
    "invalid api key",
    "oauth token expired",
];

/// Phrases a CLI prints while it waits for a person to allow something.
/// Matched only to keep an assignment out of that prompt — never answered.
///
/// The first four came from watching both CLIs start in a folder they had not
/// seen before. Every freshly launched Codex and Claude Code opens on a trust
/// dialog, which prints and then goes quiet — exactly what a ready composer
/// looks like from outside. Pasting an assignment there loses the assignment
/// and lets FlagForge AI's own carriage return answer the question, which is the
/// one thing it must never do.
const PERMISSION_MARKERS: &[&str] = &[
    "do you trust",
    "trust this folder",
    "quick safety check",
    "do you want to",
    "allow this",
    "permission to",
    "approve this",
];

/// The phrases that gate a pane on their own, because the sentence *is* the
/// instruction to a person rather than a question with an answer under it.
const HALT_MARKERS: &[&str] = &["press enter to continue", "enter to confirm"];

/// The answers a CLI draws underneath a question it is really waiting on.
///
/// A question by itself is only a sentence, and the same sentence turns up in
/// documentation, in a diff, in a grep hit and — for a squad working on
/// FlagForge AI — in this very file. A live prompt is the only place the choices
/// appear with it.
const CHOICE_MARKERS: &[&str] = &["1. yes", "1) yes", "y/n", "yes/no"];

/// The end of what a pane is showing: where a CLI's prompt lives.
///
/// A question is always the last thing drawn; anything further up has been
/// scrolled past. Judging the whole visible screen is what put four of five
/// agents into `needs permission` while every one of them was working — they
/// were reading a codebase that contains the words "do you want to" — and a
/// gated agent is not parsed, not briefed and not delivered to, so the
/// operator's "tell builder-1 to stop" queued behind a dialog nobody had seen.
const PROMPT_WINDOW_CHARS: usize = 700;

/// The tail of the visible screen, where a prompt would be.
fn prompt_window(visible: &str) -> String {
    let characters: Vec<char> = visible.chars().collect();
    characters[characters.len().saturating_sub(PROMPT_WINDOW_CHARS)..]
        .iter()
        .collect()
}

/// Whether this pane is sitting on a question only a person can answer.
fn awaiting_person(scope: &str) -> bool {
    output_mentions(scope, HALT_MARKERS)
        || (output_mentions(scope, PERMISSION_MARKERS) && output_mentions(scope, CHOICE_MARKERS))
}

const USAGE_MARKERS: &[&str] = &[
    "usage limit",
    "rate limit",
    "quota exceeded",
    "too many requests",
    "you have exceeded",
    "upgrade your plan",
];

/// Whether a CLI's output contains one of these phrases, ignoring layout.
///
/// A full-screen TUI does not separate words with spaces — it positions each
/// run of text with a cursor-movement escape, so once those are stripped
/// "Do you trust the contents" arrives as `doyoutrustthecontents`. Matching on
/// the literal phrase therefore missed every real trust dialog on this machine.
/// Whitespace is removed from both sides before comparing, which costs a few
/// more false positives and buys never typing into a question. A false positive
/// only ever means "open that terminal and look", which is safe; a false
/// negative means answering a permission prompt on the user's behalf.
fn output_mentions(output: &str, markers: &[&str]) -> bool {
    let squashed: String = output
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    markers.iter().any(|marker| {
        let marker: String = marker.chars().filter(|c| !c.is_whitespace()).collect();
        squashed.contains(&marker)
    })
}

fn manager_root_dir<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Could not resolve the FlagForge AI data folder: {e}"))?;
    Ok(brain::manager_root(&dir))
}

/// Creates this request's own directory and writes the two files the CLI is
/// given. Nothing else is ever placed there, and the directory name is checked
/// rather than trusted even though FlagForge AI generated it.
fn prepare_request_directory(
    app: &AppHandle,
    request_id: &str,
    package: &brain::ManagerContextPackage,
) -> Result<models::ManagerPaths, String> {
    let root = manager_root_dir(app)?;
    let request_dir = brain::request_directory(&root, request_id)?;

    // A leftover directory from a previous attempt would leave a stale
    // proposal where this attempt's answer belongs.
    let _ = fs::remove_dir_all(&request_dir);
    fs::create_dir_all(&request_dir)
        .map_err(|e| format!("Could not create the Manager's folder: {e}"))?;

    let schema_file = request_dir.join("schema.json");
    let context_file = request_dir.join("context.json");
    let proposal_file = request_dir.join(brain::validate::PROPOSAL_FILE_NAME);

    fs::write(
        &schema_file,
        serde_json::to_string_pretty(&brain::proposal_schema())
            .map_err(|e| format!("Could not write the Manager's schema: {e}"))?,
    )
    .map_err(|e| format!("Could not write the Manager's schema: {e}"))?;
    fs::write(
        &context_file,
        serde_json::to_string_pretty(package)
            .map_err(|e| format!("Could not write the Manager's context: {e}"))?,
    )
    .map_err(|e| format!("Could not write the Manager's context: {e}"))?;

    Ok(models::ManagerPaths {
        request_dir,
        schema_file,
        proposal_file,
    })
}

/// What the Manager screen shows before anything is started.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManagerBrainOptions {
    choice: brain::BrainRuntimeChoice,
    capacity: manager::WorkspaceCapacity,
    /// The tier planning would use, and why.
    recommended_tier: classify::ModelTier,
    tier_reasons: Vec<String>,
    /// The model FlagForge AI could actually name to that runtime, if any.
    recommended_model_id: Option<String>,
    /// Always exactly this. Said before the user spends anything.
    usage_notice: String,
    api_key_notice: String,
}

const API_KEY_NOTICE: &str =
    "Uses your signed-in Claude Code or Codex CLI allowance. No API key required.";

#[tauri::command]
fn manager_brain_options(
    app: AppHandle,
    workspace_configuration_id: String,
    user_request: String,
    intelligence: brain::ManagerIntelligence,
    model_preference: brain::ManagerModelPreference,
) -> Result<ManagerBrainOptions, String> {
    let workspace = load_workspace(&app)?;
    let configuration = configuration_for(&workspace, &workspace_configuration_id)?;
    let capacity = capacity_now(&app, &configuration);
    let runtimes = runtime::detect_all();

    let excluded = brain_failed_runtimes(&workspace, &workspace_configuration_id);
    let choice = brain::select_brain_runtime(intelligence, &runtimes, &excluded);

    // Classifying costs nothing and is what the tier is chosen from.
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == configuration.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;
    let trimmed = user_request.trim().to_string();
    let (classification, chars) = if trimmed.len() >= 12 {
        let root = validate_project_path(&project.canonical_path)?;
        let context = context::build(&root, &trimmed, &ContextLimits::default());
        let size = classify::estimate_context_size(&trimmed, &context);
        (classify::classify(&trimmed, &context), size)
    } else {
        // Nothing typed yet: show what a small request would use, rather than
        // reading the project to answer a question nobody asked.
        (
            classify::TaskClassification {
                complexity: classify::TaskComplexity::Low,
                confidence: 0.5,
                reasons: Vec::new(),
                estimated_affected_files: 1,
                sensitive_areas: Vec::new(),
                touches_sensitive_area: false,
            },
            0,
        )
    };

    let (tier, tier_reasons) = brain::brain_tier(model_preference, &classification, chars);
    let recommended_model_id = choice
        .runtime_id
        .as_deref()
        .and_then(|id| models::model_for_tier(id, tier))
        .map(|entry| entry.stable_model_id);

    Ok(ManagerBrainOptions {
        usage_notice: match choice.runtime_id.as_deref() {
            Some(_) => "This starts one Claude Code or Codex CLI session using your signed-in account allowance. FlagForge AI does not require an API key and does not charge model usage itself."
                .to_string(),
            None => "FlagForge AI's own planner runs locally and uses no account allowance."
                .to_string(),
        },
        api_key_notice: API_KEY_NOTICE.to_string(),
        choice,
        capacity,
        recommended_tier: tier,
        tier_reasons,
        recommended_model_id,
    })
}

/// Runtimes that already failed to plan this workspace's live request.
fn brain_failed_runtimes(workspace: &records::Workspace, configuration_id: &str) -> Vec<String> {
    workspace
        .manager_brain_sessions
        .iter()
        .filter(|session| {
            session.workspace_configuration_id == configuration_id
                && matches!(
                    session.status,
                    brain::ManagerBrainSessionStatus::Failed
                        | brain::ManagerBrainSessionStatus::InvalidProposal
                        | brain::ManagerBrainSessionStatus::UsageLimitReached
                )
        })
        .map(|session| session.runtime_id.clone())
        .collect()
}

fn git_baseline(root: &Path) -> brain::GitBaseline {
    let git = git::inspect(root, &ContextLimits::default());
    brain::GitBaseline {
        is_repository: git.is_repository,
        head: git.head_commit_short.clone(),
        dirty: git.has_uncommitted_changes,
        changed_paths: git
            .changed_files_preview
            .iter()
            .map(|file| file.path.clone())
            .collect(),
    }
}

/// Everything the renderer sends to open a planning request. One struct rather
/// than eight parameters, so adding a setting is not a signature change.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManagerBrainRequestInput {
    user_request: String,
    constraints: manager::ManagerConstraints,
    maximum_agents: Option<usize>,
    budget_preference: manager::BudgetPreference,
    intelligence: brain::ManagerIntelligence,
    model_preference: brain::ManagerModelPreference,
}

/// Builds the deterministic plan, then — unless the user asked for that alone —
/// starts one CLI session to propose a better one.
///
/// The deterministic plan is always produced first. It is the fallback, the
/// comparison, and what the user gets immediately if no CLI is ready.
#[tauri::command]
async fn start_manager_brain(
    app: AppHandle,
    workspace_configuration_id: String,
    request: ManagerBrainRequestInput,
) -> Result<manager::ManagerProposal, String> {
    let ManagerBrainRequestInput {
        user_request,
        constraints,
        maximum_agents,
        budget_preference,
        intelligence,
        model_preference,
    } = request;

    // The deterministic Manager owns validation of the request itself.
    let proposal = build_manager_plan(
        app.clone(),
        workspace_configuration_id.clone(),
        user_request,
        constraints,
        maximum_agents,
        budget_preference,
    )?;

    if intelligence == brain::ManagerIntelligence::DeterministicOnly {
        return Ok(proposal);
    }

    let runtimes = runtime::detect_all();
    let workspace = load_workspace(&app)?;
    let excluded = brain_failed_runtimes(&workspace, &workspace_configuration_id);
    let choice = brain::select_brain_runtime(intelligence, &runtimes, &excluded);

    let Some(runtime_id) = choice.runtime_id.clone() else {
        // Nothing to start, and the deterministic plan is already made.
        with_workspace(&app, |workspace| {
            workspace.manager_brain_events.push(brain::brain_event(
                &proposal.request.id,
                None,
                brain::ManagerBrainEventType::DeterministicFallbackUsed,
                choice.reason.clone(),
                0,
            ));
            Ok(())
        })?;
        return Ok(proposal);
    };

    launch_brain_session(
        &app,
        &proposal,
        &runtime_id,
        model_preference,
        1,
        Vec::new(),
    )
    .await?;
    Ok(proposal)
}

/// Starts one Manager session for an existing request.
async fn launch_brain_session(
    app: &AppHandle,
    proposal: &manager::ManagerProposal,
    runtime_id: &str,
    model_preference: brain::ManagerModelPreference,
    attempt: u32,
    answers: Vec<brain::UserAnswer>,
) -> Result<brain::ManagerBrainSession, String> {
    let workspace = load_workspace(app)?;
    let configuration =
        configuration_for(&workspace, &proposal.request.workspace_configuration_id)?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == proposal.request.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;

    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(
        &root,
        &proposal.request.user_request,
        &ContextLimits::default(),
    );
    let capacity = capacity_now(app, &configuration);
    let runtimes = runtime::detect_all();

    let (package, metadata) = brain::build_context_package(
        &proposal.request,
        &context,
        &proposal.classification,
        &capacity,
        &runtimes,
        &answers,
        proposal.graph.tasks.len(),
    );

    let paths = prepare_request_directory(app, &proposal.request.id, &package)?;
    let owned_root = manager_root_dir(app)?;

    let chars = classify::estimate_context_size(&proposal.request.user_request, &context);
    let (mut tier, _) = brain::brain_tier(model_preference, &proposal.classification, chars);
    // Repeated failed attempts are one of the few things worth paying more for:
    // the same model has already not managed this request twice.
    if attempt > 1 && model_preference == brain::ManagerModelPreference::Automatic {
        tier = tier.upgraded();
    }
    let recommended = models::model_for_tier(runtime_id, tier);
    let reasoning = recommended
        .as_ref()
        .filter(|entry| entry.supports_reasoning_level)
        .map(|_| brain::brain_effort(tier));

    // The transport decides how the prompt asks for the answer, so the flags
    // are built before the prompt is rendered.
    let probe = models::manager_launch_flags(
        runtime_id,
        &paths,
        &owned_root,
        recommended
            .as_ref()
            .map(|entry| entry.stable_model_id.as_str()),
        reasoning,
        "probe",
    )?;
    let prompt = brain::render_planning_prompt(&package, probe.transport, &paths.proposal_file);
    if prompt.len() > models::MAX_MANAGER_PROMPT_BYTES {
        return Err(
            "This project needs more context than FlagForge AI can send in one planning request. Use FlagForge AI's own planner, or narrow the request."
                .to_string(),
        );
    }

    let launch_flags = models::manager_launch_flags(
        runtime_id,
        &paths,
        &owned_root,
        recommended
            .as_ref()
            .map(|entry| entry.stable_model_id.as_str()),
        reasoning,
        &prompt,
    )?;

    let session_id = format!("brn_{}", store::now_millis());
    let brain_session = brain::ManagerBrainSession {
        id: session_id.clone(),
        manager_request_id: proposal.request.id.clone(),
        workspace_configuration_id: proposal.request.workspace_configuration_id.clone(),
        project_id: proposal.request.project_id.clone(),
        runtime_id: runtime_id.to_string(),
        runtime_session_id: None,
        // The Manager never takes one of the workspace's panes.
        terminal_configuration_id: None,
        status: brain::ManagerBrainSessionStatus::Starting,
        transport: launch_flags.transport,
        requested_model_recommendation: recommended
            .as_ref()
            .map(|entry| entry.stable_model_id.clone()),
        requested_model_tier: tier,
        requested_reasoning_level: reasoning,
        confirmed_launch_model: None,
        attempt,
        question_round: 0,
        started_at: store::now_millis(),
        ready_at: None,
        proposal_received_at: None,
        ended_at: None,
        failure_code: None,
        failure_summary: None,
        git_baseline: Some(git_baseline(&root)),
        launch_notes: launch_flags.notes.clone(),
    };

    let prepared = prepare_launch(
        app,
        &proposal.request.project_id,
        runtime_id,
        session::SessionRequest {
            task_id: None,
            agent_run_id: None,
            agent_role: records::AgentRole::Planner,
            workspace_configuration_id: Some(proposal.request.workspace_configuration_id.clone()),
            // No pane: this session is not part of the grid.
            terminal_configuration_id: None,
            transport: session::SessionTransport::Pty,
            columns: 120,
            rows: 40,
            maximum_concurrent: session::machine_session_capacity(),
            extra_environment: Vec::new(),
            // The only session FlagForge AI keeps a copy of, because one CLI
            // answers on stdout rather than into a file.
            capture_output: true,
            // And the only session nothing is ever written to: its request is
            // already on its command line.
            accepts_input: false,
            expose_working_directory: true,
        },
        &launch_flags.args,
    )?;

    // Starting the PTY and writing the record that owns it are one operation,
    // under the lifecycle lock, in one blocking closure.
    //
    // Split, a deletion could snapshot this workspace's live sessions before the
    // PTY existed and forget the workspace before the record naming it was
    // written — the process outlives both halves, owned by nothing and stopped
    // by no-one. Rechecking the workspace under the write lock afterwards only
    // narrowed that window; holding the lifecycle lock across both closes it.
    // The lock is taken inside the closure because this is an async fn and a
    // plain mutex guard cannot be held across an await.
    let confirmed_model = launch_flags.confirmed_model_id.clone();
    let request_id = proposal.request.id.clone();
    let workspace_id = proposal.request.workspace_configuration_id.clone();
    let started_app = app.clone();
    let mut session_to_store = brain_session.clone();
    let stored_metadata = metadata.clone();
    let outcome: Result<(brain::ManagerBrainSession, Result<(), String>), String> =
        tauri::async_runtime::spawn_blocking(move || {
            let _lifecycle = SWARM_LIFECYCLE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let app = started_app;
            let started = {
                let manager = session_manager(&app);
                let events = session_events(&app);
                manager.start_session(&prepared.plan, prepared.request, events)
            };

            match started {
                Ok(record) => {
                    session_to_store.runtime_session_id = Some(record.id);
                    session_to_store.status = brain::ManagerBrainSessionStatus::Analyzing;
                    session_to_store.confirmed_launch_model = confirmed_model;
                }
                Err(error) => {
                    session_to_store.status = brain::ManagerBrainSessionStatus::Failed;
                    session_to_store.failure_code = Some(brain::BrainFailureCode::LaunchRefused);
                    session_to_store.failure_summary = Some(error);
                    session_to_store.ended_at = Some(store::now_millis());
                }
            }

            let persisted = store_brain_session_launch(
                &app,
                &session_to_store,
                &stored_metadata,
                &request_id,
                &workspace_id,
            );
            if let Err(error) = &persisted {
                // Still under the lifecycle lock, so nothing can adopt the
                // process between the failed write and taking it back down.
                if let Some(session_id) = session_to_store.runtime_session_id.as_deref() {
                    let _ = session_manager(&app).stop_session(session_id, &session_events(&app));
                }
                return Ok((session_to_store, Err(error.clone())));
            }
            Ok((session_to_store, Ok(())))
        })
        .await
        .map_err(|error| format!("The Manager session could not be started: {error}"))?;

    let (brain_session, persisted) = outcome?;
    persisted?;
    Ok(brain_session)
}

/// Writes the Manager session, its context metadata and its opening events.
///
/// Separate only so `launch_brain_session` can call it from inside the same
/// blocking closure that started the PTY, with the lifecycle lock held across
/// both.
fn store_brain_session_launch(
    app: &AppHandle,
    stored: &brain::ManagerBrainSession,
    metadata: &brain::ManagerContextPackageMetadata,
    request_id: &str,
    workspace_id: &str,
) -> Result<(), String> {
    let stored = stored.clone();
    let metadata = metadata.clone();
    let request_id = request_id.to_string();
    with_workspace(app, |workspace| {
        // The caller holds the lifecycle lock, so a deletion cannot be in
        // flight — but a workspace removed before this launch began is still
        // possible, and its Manager has nothing left to belong to.
        if !workspace
            .workspace_configurations
            .iter()
            .any(|configuration| configuration.id == workspace_id)
        {
            return Err("That workspace was deleted while the Manager was starting.".to_string());
        }
        // One live Manager session per request.
        workspace
            .manager_brain_sessions
            .retain(|session| session.manager_request_id != request_id);
        workspace.manager_brain_sessions.push(stored.clone());
        workspace
            .manager_context_metadata
            .retain(|entry| entry.manager_request_id != request_id);
        workspace.manager_context_metadata.push(metadata.clone());

        for (index, (event_type, message)) in [
            (
                brain::ManagerBrainEventType::BrainRuntimeSelected,
                format!("Planning with {}.", stored.runtime_id),
            ),
            (
                brain::ManagerBrainEventType::ContextPackageBuilt,
                format!(
                    "{} files described, {} excluded.",
                    metadata.file_count, metadata.excluded_path_count
                ),
            ),
            (
                brain::ManagerBrainEventType::BrainSessionStarted,
                if stored.status == brain::ManagerBrainSessionStatus::Failed {
                    stored
                        .failure_summary
                        .clone()
                        .unwrap_or_else(|| "The Manager session did not start.".to_string())
                } else {
                    "Manager session started with the planning request already on its command line."
                        .to_string()
                },
            ),
        ]
        .into_iter()
        .enumerate()
        {
            workspace.manager_brain_events.push(brain::brain_event(
                &request_id,
                Some(&stored.id),
                event_type,
                message,
                index,
            ));
        }
        Ok(())
    })
}

/// Polls one Manager session: what it is doing, and whether its answer has
/// arrived, been read, checked and reconciled.
#[tauri::command]
fn manager_brain_state(
    app: AppHandle,
    request_id: String,
) -> Result<brain::ManagerBrainView, String> {
    let workspace = load_workspace(&app)?;
    let session = workspace
        .manager_brain_sessions
        .iter()
        .find(|session| session.manager_request_id == request_id)
        .cloned();

    let versions: Vec<brain::CliManagerProposalVersion> = workspace
        .manager_proposal_versions
        .iter()
        .filter(|entry| entry.manager_request_id == request_id)
        .cloned()
        .collect();
    let mut events: Vec<brain::ManagerBrainEvent> = workspace
        .manager_brain_events
        .iter()
        .filter(|entry| entry.manager_request_id == request_id)
        .cloned()
        .collect();
    events.sort_by_key(|entry| entry.created_at);

    let graph = workspace
        .manager_task_graphs
        .iter()
        .find(|entry| entry.manager_request_id == request_id)
        .cloned();

    let Some(mut session) = session else {
        // No CLI was used: the deterministic plan is the plan.
        return Ok(brain::ManagerBrainView {
            session: None,
            versions,
            events,
            graph,
            questions: Vec::new(),
            can_retry: false,
            can_fall_back: false,
        });
    };

    if !session.status.is_settled() {
        session = advance_brain_session(&app, session, &workspace)?;
    }

    let questions = versions
        .last()
        .map(|version| version.proposal.user_questions.clone())
        .unwrap_or_default();

    Ok(brain::ManagerBrainView {
        can_retry: session.status.is_settled()
            && session.status != brain::ManagerBrainSessionStatus::ProposalReceived
            && session.attempt < brain::MAX_BRAIN_ATTEMPTS,
        can_fall_back: session.status != brain::ManagerBrainSessionStatus::ProposalReceived,
        graph: load_workspace(&app)
            .ok()
            .and_then(|workspace| {
                workspace
                    .manager_task_graphs
                    .into_iter()
                    .find(|entry| entry.manager_request_id == request_id)
            })
            .or(graph),
        versions: load_workspace(&app)
            .map(|workspace| {
                workspace
                    .manager_proposal_versions
                    .into_iter()
                    .filter(|entry| entry.manager_request_id == request_id)
                    .collect()
            })
            .unwrap_or(versions),
        events,
        questions,
        session: Some(session),
    })
}

/// One step of the Manager session's own state machine.
///
/// Nothing here decides the session succeeded because it went quiet: a proposal
/// has to exist, be stable, parse, and pass validation before the status moves
/// to `ProposalReceived`.
fn advance_brain_session(
    app: &AppHandle,
    mut session: brain::ManagerBrainSession,
    workspace: &records::Workspace,
) -> Result<brain::ManagerBrainSession, String> {
    let manager = session_manager(app);
    let live = session
        .runtime_session_id
        .as_deref()
        .and_then(|id| manager.get_session(id));
    let captured = session
        .runtime_session_id
        .as_deref()
        .and_then(|id| manager.captured_output(id));
    let output = captured
        .as_ref()
        .map(|(text, _)| text.as_str())
        .unwrap_or("");

    // Blocked on the user is not the same as working, and is never described
    // as working.
    if output_mentions(output, AUTH_MARKERS) {
        session.status = brain::ManagerBrainSessionStatus::AuthenticationRequired;
        session.failure_code = Some(brain::BrainFailureCode::AuthenticationRequired);
        session.failure_summary = Some(
            "The Manager CLI needs you to sign in. Open the Manager terminal and log in there — FlagForge AI never does this for you."
                .to_string(),
        );
        return persist_brain_session(app, session);
    }
    if output_mentions(output, USAGE_MARKERS) {
        session.status = brain::ManagerBrainSessionStatus::UsageLimitReached;
        session.failure_code = Some(brain::BrainFailureCode::UsageLimit);
        session.failure_summary =
            Some("The Manager CLI reported a usage limit on your account.".to_string());
        return persist_brain_session(app, session);
    }

    let paths = {
        let root = manager_root_dir(app)?;
        let request_dir = brain::request_directory(&root, &session.manager_request_id)?;
        request_dir.join(brain::validate::PROPOSAL_FILE_NAME)
    };

    // Is the answer here, and has it stopped changing?
    let raw = match session.transport {
        models::ProposalTransport::OutputFile => {
            match brain::validate::inspect_proposal_file(&paths, None) {
                brain::ProposalFileState::Missing => None,
                brain::ProposalFileState::Rejected(reason) => {
                    session.status = brain::ManagerBrainSessionStatus::InvalidProposal;
                    session.failure_code = Some(brain::BrainFailureCode::ProposalRejected);
                    session.failure_summary = Some(reason);
                    return persist_brain_session(app, session);
                }
                brain::ProposalFileState::Changing { length, modified } => {
                    // Two looks have to agree before a byte is read.
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    match brain::validate::inspect_proposal_file(&paths, Some((length, modified))) {
                        brain::ProposalFileState::Stable { length, .. } => {
                            Some(brain::read_proposal_file(&paths, length)?)
                        }
                        _ => None,
                    }
                }
                brain::ProposalFileState::Stable { length, .. } => {
                    Some(brain::read_proposal_file(&paths, length)?)
                }
            }
        }
        models::ProposalTransport::CapturedStdout => {
            let truncated = captured.as_ref().map(|(_, cut)| *cut).unwrap_or(false);
            brain::extract_marked_json(output, &session.manager_request_id, truncated).ok()
        }
    };

    let Some(raw) = raw else {
        // Still nothing. Exited without answering, or simply not finished.
        let exited = live
            .as_ref()
            .map(|record| !record.status.is_live())
            .unwrap_or(true);
        if exited {
            session.status = brain::ManagerBrainSessionStatus::Failed;
            session.failure_code = Some(brain::BrainFailureCode::NoProposalProduced);
            // No "open its terminal": the Manager's planning session
            // deliberately has no pane, so that advice sent people looking for
            // something that does not exist.
            session.failure_summary = Some(
                "The Manager's own CLI session ended without answering, so FlagForge AI planned this itself. The plan below is FlagForge AI's own."
                    .to_string(),
            );
            session.ended_at = Some(store::now_millis());
        } else if store::now_millis().saturating_sub(session.started_at) > BRAIN_TIMEOUT_MS {
            session.status = brain::ManagerBrainSessionStatus::Failed;
            session.failure_code = Some(brain::BrainFailureCode::NoProposalProduced);
            session.failure_summary = Some(
                "The Manager has been planning for ten minutes without answering.".to_string(),
            );
        } else if !output.is_empty() {
            session.status = brain::ManagerBrainSessionStatus::AwaitingProposal;
            if session.ready_at.is_none() {
                session.ready_at = Some(store::now_millis());
            }
        } else {
            session.status = brain::ManagerBrainSessionStatus::WaitingForCli;
        }
        return persist_brain_session(app, session);
    };

    process_brain_proposal(app, session, workspace, &raw)
}

/// Parses, validates and reconciles one answer, and saves the result.
fn process_brain_proposal(
    app: &AppHandle,
    mut session: brain::ManagerBrainSession,
    workspace: &records::Workspace,
    raw: &str,
) -> Result<brain::ManagerBrainSession, String> {
    let request_id = session.manager_request_id.clone();

    let mut proposal = match brain::parse_proposal(raw) {
        Ok(parsed) => parsed,
        Err(reason) => {
            session.status = brain::ManagerBrainSessionStatus::InvalidProposal;
            session.failure_code = Some(brain::BrainFailureCode::ProposalNotJson);
            session.failure_summary = Some(reason.clone());
            let _ = with_workspace(app, |workspace| {
                workspace.manager_brain_events.push(brain::brain_event(
                    &request_id,
                    Some(&session.id),
                    brain::ManagerBrainEventType::ProposalRejected,
                    reason,
                    0,
                ));
                Ok(())
            });
            return persist_brain_session(app, session);
        }
    };

    let (request, deterministic_graph) = load_plan(workspace, &request_id)?;
    let configuration = configuration_for(workspace, &request.workspace_configuration_id)?;
    let capacity = capacity_now(app, &configuration);

    let expectations = brain::ProposalExpectations {
        request_id: request_id.clone(),
        workspace_configuration_id: request.workspace_configuration_id.clone(),
        project_id: request.project_id.clone(),
        brain_session_id: session.id.clone(),
        capacity: capacity
            .available_terminals
            .min(capacity.maximum_concurrent),
        maximum_agents: request.maximum_agents,
        ready_runtime_ids: capacity.ready_runtime_ids.clone(),
        seen_proposal_ids: workspace
            .manager_proposal_versions
            .iter()
            .filter(|entry| entry.manager_request_id == request_id)
            .map(|entry| entry.proposal.proposal_id.clone())
            .collect(),
        // The deterministic graph's ids are already spoken for.
        reserved_task_ids: deterministic_graph
            .tasks
            .iter()
            .map(|task| task.id.clone())
            .collect(),
    };

    let mut validation = brain::validate::validate_proposal(&mut proposal, &expectations);

    // Rebuild the deterministic proposal, which is both the comparison and the
    // fallback. Cheap: it is pure and calls nothing.
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;
    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(&root, &request.user_request, &ContextLimits::default());
    let classification = classify::classify(&request.user_request, &context);
    let refinement = refine_for(workspace, &request, &classification, &context);
    let deterministic = manager::propose(
        &request,
        &classification,
        &refinement,
        &context,
        &configuration,
        &capacity,
        &manager::RoutingPolicy::default(),
        classify::estimate_context_size(&request.user_request, &context),
    );

    // Did the Manager change the project while it was supposed to be reading?
    let mut change_warning = None;
    if let Some(baseline) = session.git_baseline.as_ref() {
        let now = git::inspect(&root, &ContextLimits::default());
        change_warning = brain::project_changed_during_planning(baseline, &now);
        if change_warning.is_some() {
            validation.warnings.push(change_warning.clone().unwrap());
        }
    }

    if !validation.valid {
        session.status = brain::ManagerBrainSessionStatus::InvalidProposal;
        session.failure_code = Some(brain::BrainFailureCode::ProposalRejected);
        session.failure_summary = Some(validation.errors.join(" "));
    } else if !proposal.user_questions.is_empty()
        && session.question_round < brain::MAX_QUESTION_ROUNDS
    {
        session.status = brain::ManagerBrainSessionStatus::NeedsUserInput;
        session.proposal_received_at = Some(store::now_millis());
    } else {
        session.status = brain::ManagerBrainSessionStatus::ProposalReceived;
        session.proposal_received_at = Some(store::now_millis());
    }

    let outcome = brain::reconcile(
        &proposal,
        &deterministic,
        &request,
        &configuration,
        &capacity,
        &classification,
        &mut validation,
    );

    let version_number = expectations.seen_proposal_ids.len() as u32 + 1;
    let version = brain::CliManagerProposalVersion {
        manager_request_id: request_id.clone(),
        version: version_number,
        brain_session_id: session.id.clone(),
        runtime_id: session.runtime_id.clone(),
        proposal: proposal.clone(),
        validation: validation.clone(),
        comparison: outcome.comparison.clone(),
        created_at: store::now_millis(),
    };
    let usable = validation.valid;
    let graph = outcome.graph.clone();
    let repairs = outcome.comparison.reconciliation_actions.len();

    with_workspace(app, |workspace| {
        // A regeneration appends; earlier proposals stay inspectable.
        workspace.manager_proposal_versions.push(version.clone());
        if usable {
            store_graph(workspace, graph.clone());
        }
        workspace.manager_brain_events.push(brain::brain_event(
            &request_id,
            Some(&session.id),
            if usable {
                brain::ManagerBrainEventType::ProposalValidated
            } else {
                brain::ManagerBrainEventType::ProposalRejected
            },
            if usable {
                format!(
                    "Version {version_number}: {} agents proposed, {repairs} adjustment{} by FlagForge AI.",
                    graph.tasks.len(),
                    if repairs == 1 { "" } else { "s" }
                )
            } else {
                validation.errors.join(" ")
            },
            0,
        ));
        if let Some(warning) = change_warning.clone() {
            workspace.manager_brain_events.push(brain::brain_event(
                &request_id,
                Some(&session.id),
                brain::ManagerBrainEventType::BrainProjectChanged,
                warning,
                1,
            ));
        }
        Ok(())
    })?;

    persist_brain_session(app, session)
}

fn persist_brain_session(
    app: &AppHandle,
    session: brain::ManagerBrainSession,
) -> Result<brain::ManagerBrainSession, String> {
    let stored = session.clone();
    with_workspace(app, |workspace| {
        workspace
            .manager_brain_sessions
            .retain(|entry| entry.id != stored.id);
        workspace.manager_brain_sessions.push(stored.clone());
        Ok(())
    })?;
    Ok(session)
}

/// Answers the Manager's questions and plans again with them in hand.
#[tauri::command]
async fn answer_manager_questions(
    app: AppHandle,
    request_id: String,
    answers: Vec<brain::UserAnswer>,
) -> Result<(), String> {
    if answers.len() > 10 {
        return Err("That is more answers than the Manager asked for.".to_string());
    }
    let cleaned: Vec<brain::UserAnswer> = answers
        .into_iter()
        .filter(|answer| !answer.answer.trim().is_empty())
        .map(|answer| brain::UserAnswer {
            question: answer.question.chars().take(500).collect(),
            answer: answer.answer.chars().take(2_000).collect(),
            answered_at: store::now_millis(),
        })
        .collect();

    let stored = cleaned.clone();
    let id = request_id.clone();
    with_workspace(&app, |workspace| {
        for answer in &stored {
            workspace.manager_answers.push(records::StoredUserAnswer {
                manager_request_id: id.clone(),
                answer: answer.clone(),
            });
        }
        workspace.manager_brain_events.push(brain::brain_event(
            &id,
            None,
            brain::ManagerBrainEventType::QuestionsAnswered,
            format!("{} answer(s) given.", stored.len()),
            0,
        ));
        Ok(())
    })?;

    retry_manager_brain(app, request_id, None).await
}

pub(crate) async fn remote_answer_manager_questions(
    app: AppHandle,
    request_id: String,
    answers: Vec<brain::UserAnswer>,
) -> Result<(), String> {
    answer_manager_questions(app, request_id, answers).await
}

/// Plans again — optionally on the other CLI. Bounded by [`MAX_BRAIN_ATTEMPTS`].
#[tauri::command]
async fn retry_manager_brain(
    app: AppHandle,
    request_id: String,
    runtime_id: Option<String>,
) -> Result<(), String> {
    let workspace = load_workspace(&app)?;
    let (request, _) = load_plan(&workspace, &request_id)?;
    let previous = workspace
        .manager_brain_sessions
        .iter()
        .find(|session| session.manager_request_id == request_id)
        .cloned();
    let attempt = previous
        .as_ref()
        .map(|session| session.attempt)
        .unwrap_or(0)
        + 1;
    if attempt > brain::MAX_BRAIN_ATTEMPTS {
        return Err(
            "The Manager has already tried as often as FlagForge AI allows. Use FlagForge AI's own planner, or start a new request."
                .to_string(),
        );
    }

    let answers: Vec<brain::UserAnswer> = workspace
        .manager_answers
        .iter()
        .filter(|entry| entry.manager_request_id == request_id)
        .map(|entry| entry.answer.clone())
        .collect();

    // Stop the previous session before starting another: one Manager at a time.
    if let Some(session_id) = previous
        .as_ref()
        .and_then(|session| session.runtime_session_id.clone())
    {
        let app = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let manager = session_manager(&app);
            let events = session_events(&app);
            manager.stop_session(&session_id, &events)
        })
        .await;
    }

    let runtimes = runtime::detect_all();
    let excluded = brain_failed_runtimes(&workspace, &request.workspace_configuration_id);
    let intelligence = match runtime_id.as_deref() {
        Some(id) if id == runtime::RUNTIME_CLAUDE_CODE => brain::ManagerIntelligence::ClaudeCode,
        Some(id) if id == runtime::RUNTIME_CODEX_CLI => brain::ManagerIntelligence::CodexCli,
        _ => brain::ManagerIntelligence::Automatic,
    };
    let choice = brain::select_brain_runtime(intelligence, &runtimes, &excluded);
    let Some(chosen) = choice.runtime_id else {
        return Err(choice.reason);
    };

    // Rebuild the deterministic proposal the retry is measured against.
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;
    let configuration = configuration_for(&workspace, &request.workspace_configuration_id)?;
    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(&root, &request.user_request, &ContextLimits::default());
    let classification = classify::classify(&request.user_request, &context);
    let capacity = capacity_now(&app, &configuration);
    let refinement = refine_for(&workspace, &request, &classification, &context);
    let deterministic = manager::propose(
        &request,
        &classification,
        &refinement,
        &context,
        &configuration,
        &capacity,
        &manager::RoutingPolicy::default(),
        classify::estimate_context_size(&request.user_request, &context),
    );

    launch_brain_session(
        &app,
        &deterministic,
        &chosen,
        brain::ManagerModelPreference::Automatic,
        attempt,
        answers,
    )
    .await?;
    Ok(())
}

/// Abandons the CLI plan and keeps FlagForge AI's own. Always available.
#[tauri::command]
async fn use_deterministic_plan(app: AppHandle, request_id: String) -> Result<(), String> {
    cancel_manager_brain(app.clone(), request_id.clone()).await?;

    let workspace = load_workspace(&app)?;
    let (request, _) = load_plan(&workspace, &request_id)?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;
    let configuration = configuration_for(&workspace, &request.workspace_configuration_id)?;
    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(&root, &request.user_request, &ContextLimits::default());
    let classification = classify::classify(&request.user_request, &context);
    let capacity = capacity_now(&app, &configuration);
    let refinement = refine_for(&workspace, &request, &classification, &context);
    let deterministic = manager::propose(
        &request,
        &classification,
        &refinement,
        &context,
        &configuration,
        &capacity,
        &manager::RoutingPolicy::default(),
        classify::estimate_context_size(&request.user_request, &context),
    );

    with_workspace(&app, |workspace| {
        store_graph(workspace, deterministic.graph.clone());
        workspace.manager_brain_events.push(brain::brain_event(
            &request_id,
            None,
            brain::ManagerBrainEventType::DeterministicFallbackUsed,
            "FlagForge AI's own planner made this plan.".to_string(),
            0,
        ));
        Ok(())
    })
}

/// Stops the Manager session and cleans up its folder. Never touches the plan.
#[tauri::command]
async fn cancel_manager_brain(app: AppHandle, request_id: String) -> Result<(), String> {
    let workspace = load_workspace(&app)?;
    let session = workspace
        .manager_brain_sessions
        .iter()
        .find(|session| session.manager_request_id == request_id)
        .cloned();

    if let Some(session_id) = session
        .as_ref()
        .and_then(|session| session.runtime_session_id.clone())
    {
        let app = app.clone();
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let manager = session_manager(&app);
            let events = session_events(&app);
            manager.stop_session(&session_id, &events)
        })
        .await;
    }

    // The request folder holds a context package describing the project. It is
    // removed with the session that needed it rather than kept around.
    if let Ok(root) = manager_root_dir(&app) {
        if let Ok(dir) = brain::request_directory(&root, &request_id) {
            let _ = fs::remove_dir_all(dir);
        }
    }

    with_workspace(&app, |workspace| {
        if let Some(entry) = workspace
            .manager_brain_sessions
            .iter_mut()
            .find(|entry| entry.manager_request_id == request_id)
        {
            if !entry.status.is_settled() {
                entry.status = brain::ManagerBrainSessionStatus::Cancelled;
                entry.failure_code = Some(brain::BrainFailureCode::Cancelled);
            }
            entry.ended_at = Some(store::now_millis());
        }
        workspace.manager_brain_events.push(brain::brain_event(
            &request_id,
            None,
            brain::ManagerBrainEventType::BrainCancelled,
            "Manager session stopped.".to_string(),
            0,
        ));
        Ok(())
    })
}

/* --- the conversational Manager ---
 *
 * A thin layer over everything above. It decides which door a message goes
 * through, writes down what was shown, and — inside a plan the user already
 * approved — pushes the existing dispatcher along. It has no privileges of its
 * own: every launch still goes through `launch_manager_agent`, every prompt
 * still goes through `dispatch_manager_prompt`, and every gate those two check
 * is checked exactly as before.
 */

/// The longest message FlagForge AI will accept. Comfortably enough for a pasted
/// stack trace, and bounded so a runaway paste cannot fill the workspace file.
const MAX_MESSAGE_CHARS: usize = 24_000;

/// Everything the conversational Manager screen renders.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ConversationView {
    conversation: conversation::ManagerConversation,
    /// The replay window only. Everything older is in `conversation.summary`.
    messages: Vec<conversation::ManagerConversationMessage>,
    brain: Option<brain::ManagerBrainView>,
    state: ManagerState,
    options: ManagerBrainOptions,
    /// How the Manager's own model is described. Never claims a launched model.
    manager_model: models::ModelConfirmation,
    /// Questions the Manager asked about the live request, answered or not.
    clarifications: Vec<refine::ClarificationQuestion>,
    /// What approving would do to the workspace: reuse, create, or refuse.
    /// Computed before approval so terminal creation is never a surprise.
    allocation: Option<execute::AllocationPlan>,
    /// Exact ProofSwarm snapshot currently on screen, including its version.
    swarm_proposal: Option<manager::SwarmProposalRecord>,
    /// True while FlagForge AI is genuinely waiting on the Manager to answer.
    working: bool,
}

/// What the renderer may change about a conversation. Ids and enum values only:
/// nothing here can become a flag, a path outside the project, or a prompt.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConversationSettingsInput {
    intelligence: brain::ManagerIntelligence,
    model_preference: brain::ManagerModelPreference,
    quality_preference: manager::BudgetPreference,
    maximum_agents: Option<usize>,
    autonomy_mode: conversation::AutonomyMode,
    /// One path per entry. Copied into every prompt's DO NOT CHANGE section.
    protected_paths: Vec<String>,
}

fn conversation_for(
    workspace: &records::Workspace,
    workspace_configuration_id: &str,
) -> Option<conversation::ManagerConversation> {
    let id = conversation::conversation_id(workspace_configuration_id);
    workspace
        .manager_conversations
        .iter()
        .find(|entry| entry.id == id)
        .cloned()
}

/// Loads this workspace's conversation, creating it the first time.
///
/// The id is derived from the workspace, so creating it twice creates the same
/// one. Anything left over from before that was true is folded in rather than
/// abandoned, so no message the user sent is stranded on an id nothing reads.
fn load_or_open_conversation(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<conversation::ManagerConversation, String> {
    let workspace = load_workspace(app)?;
    let id = conversation::conversation_id(workspace_configuration_id);
    let strays: Vec<conversation::ManagerConversation> = workspace
        .manager_conversations
        .iter()
        .filter(|entry| {
            entry.workspace_configuration_id == workspace_configuration_id && entry.id != id
        })
        .cloned()
        .collect();

    if strays.is_empty() {
        if let Some(existing) = conversation_for(&workspace, workspace_configuration_id) {
            return Ok(existing);
        }
    }

    let configuration = configuration_for(&workspace, workspace_configuration_id)?;
    // The liveliest stray is the one the user was actually talking to.
    let adopted = strays.iter().max_by_key(|entry| entry.updated_at).cloned();
    let opened = conversation_for(&workspace, workspace_configuration_id)
        .or_else(|| {
            adopted
                .clone()
                .map(|entry| conversation::ManagerConversation {
                    id: id.clone(),
                    ..entry
                })
        })
        .unwrap_or_else(|| {
            conversation::new_conversation(workspace_configuration_id, &configuration.project_id)
        });

    let stored = opened.clone();
    let stray_ids: Vec<String> = strays.into_iter().map(|entry| entry.id).collect();
    with_workspace(app, |workspace| {
        workspace
            .manager_conversations
            .retain(|entry| entry.id != stored.id && !stray_ids.contains(&entry.id));
        workspace.manager_conversations.push(stored.clone());
        for message in workspace.manager_conversation_messages.iter_mut() {
            if stray_ids.contains(&message.conversation_id) {
                message.conversation_id = stored.id.clone();
            }
        }
        Ok(())
    })?;
    Ok(opened)
}

fn save_conversation(
    app: &AppHandle,
    conversation: &conversation::ManagerConversation,
    messages: Vec<conversation::ManagerConversationMessage>,
) -> Result<(), String> {
    // The screen polls every couple of seconds. Writing the workspace file on
    // every poll would be all disk and no change, so a poll that learned
    // nothing writes nothing.
    let unchanged = messages.is_empty()
        && load_workspace(app)?
            .manager_conversations
            .iter()
            .any(|entry| {
                entry.id == conversation.id
                    && conversation::ManagerConversation {
                        updated_at: entry.updated_at,
                        ..conversation.clone()
                    } == *entry
            });
    if unchanged {
        return Ok(());
    }

    let mut updated = conversation.clone();
    updated.updated_at = store::now_millis();
    with_workspace(app, |workspace| {
        workspace
            .manager_conversations
            .retain(|entry| entry.id != updated.id);
        workspace.manager_conversations.push(updated.clone());
        workspace
            .manager_conversation_messages
            .extend(messages.clone());
        Ok(())
    })
}

fn conversation_messages(
    workspace: &records::Workspace,
    conversation_id: &str,
) -> Vec<conversation::ManagerConversationMessage> {
    let mut messages: Vec<conversation::ManagerConversationMessage> = workspace
        .manager_conversation_messages
        .iter()
        .filter(|entry| entry.conversation_id == conversation_id)
        .cloned()
        .collect();
    messages.sort_by_key(|entry| entry.created_at);
    messages
}

/// The Manager's own explanation of a plan, in the words the user reads.
///
/// Assembled from what the Manager actually decided — team size, the reasons it
/// recorded, and the roles it rejected — so nothing here is a stock sentence
/// dressed up as an explanation.
fn proposal_summary(proposal: &manager::ManagerProposal, total_terminals: usize) -> String {
    let count = proposal.graph.tasks.len();
    let refinement = &proposal.refinement;

    // Destructive wording is answered before anything else, because the honest
    // reply to "delete everything" is a warning and a question, not a plan.
    if refinement.destructive_risk.destructive_language_detected {
        let mut lines = vec![format!(
            "I can rebuild this, but deleting the whole project would take your build configuration and signing setup with it. {}",
            refinement.destructive_risk.safe_alternative
        )];
        lines.push("I would keep:".to_string());
        for candidate in &refinement.destructive_risk.preservation_candidates {
            lines.push(format!("· {candidate}"));
        }
        if refinement.clarification_required {
            lines.push("Before I plan it, I need one thing from you.".to_string());
        }
        return lines.join("\n");
    }

    let mut lines = vec![format!(
        "I read this as {} — {}. {} agent{} is the smallest team that can do it.",
        refinement.request_type.label(),
        refinement.interpreted_intent,
        count,
        if count == 1 { "" } else { "s" }
    )];
    lines.push(format!(
        "What I will have built: {}",
        refinement.refined_objective
    ));
    if refinement.files.requires_agent_discovery {
        lines.push(
            "I could not pin down the exact file from names alone, so the agent will search for it inside a bounded folder rather than being pointed at the wrong one."
                .to_string(),
        );
    }

    for reason in proposal.team.reasons.iter().take(3) {
        lines.push(format!("· {reason}"));
    }

    if !proposal.team.rejected_extra_agents.is_empty() {
        let rejected: Vec<String> = proposal
            .team
            .rejected_extra_agents
            .iter()
            .take(3)
            .map(|entry| format!("{} — {}", entry.role.label(), entry.reason))
            .collect();
        lines.push(format!("I did not add: {}", rejected.join("; ")));
    }

    let idle = total_terminals.saturating_sub(count);
    if idle > 0 {
        lines.push(format!(
            "{idle} terminal{} will stay idle. A free terminal is not a reason to add an agent.",
            if idle == 1 { "" } else { "s" }
        ));
    }

    for risk in proposal.risks.iter().take(2) {
        lines.push(format!("Worth knowing: {risk}"));
    }

    lines.join("\n")
}

/// Answers a question about work that already exists, from what was recorded.
///
/// Nothing here re-plans and nothing here invents: every sentence traces to a
/// stored assignment, dispatch, report or verification row. A question about
/// running work that was answered by starting a second team would be both
/// wrong and expensive.
async fn answer_status_query(
    app: &AppHandle,
    conversation: &conversation::ManagerConversation,
    query: conversation::StatusQuery,
    index: usize,
) -> Result<Vec<conversation::ManagerConversationMessage>, String> {
    let Some(request_id) = conversation.active_request_id.clone() else {
        return Ok(Vec::new());
    };
    let workspace = load_workspace(app)?;
    let Ok((request, graph)) = load_plan(&workspace, &request_id) else {
        return Ok(Vec::new());
    };
    let ordered = &graph.tasks;

    let say = |content: String, offset: usize| {
        conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ExecutionUpdate,
            content,
            index + offset,
        )
    };

    let terminal_name = |task: &manager::ManagerTask| -> String {
        configuration_for(&workspace, &request.workspace_configuration_id)
            .ok()
            .and_then(|configuration| {
                configuration
                    .terminals
                    .iter()
                    .find(|terminal| {
                        Some(&terminal.id) == task.assigned_terminal_configuration_id.as_ref()
                    })
                    .map(|terminal| terminal.display_name.clone())
            })
            .unwrap_or_else(|| "no terminal yet".to_string())
    };

    let lines = match query {
        conversation::StatusQuery::StopAllAgents => {
            let sessions = session_manager(app);
            let events = session_events(app);
            let ids: Vec<String> = ordered
                .iter()
                .filter_map(|task| task.assigned_terminal_configuration_id.as_deref())
                .filter_map(|terminal| sessions.session_for_terminal(terminal))
                .map(|record| record.id)
                .collect();
            let stopped = sessions.stop_sessions(&ids, &events).len();
            cancel_manager_request(app.clone(), request_id.clone())?;
            vec![format!(
                "Stopped {stopped} running agent session{}. Nothing further will be sent. Whatever they already changed in your project is still there — FlagForge AI does not undo an agent's work.",
                if stopped == 1 { "" } else { "s" }
            )]
        }
        conversation::StatusQuery::RetryWith(runtime_id) => {
            // A runtime change is a change to the plan, so it goes back through
            // approval rather than quietly relaunching somewhere else.
            vec![format!(
                "I can move this to {}. That changes the plan, so I will re-plan it and show you the new one before anything starts — say “{} instead” and I will.",
                runtime_display_name(&runtime_id),
                runtime_display_name(&runtime_id)
            )]
        }
        conversation::StatusQuery::WhatIsHappening => {
            let mut lines = vec![format!(
                "{} assignment{} in this plan.",
                ordered.len(),
                if ordered.len() == 1 { "" } else { "s" }
            )];
            for task in ordered {
                let (report, results) = records::assignment_outcome(&workspace, &task.id);
                let owned: Vec<verify::VerificationResult> = results.into_iter().cloned().collect();
                lines.push(format!(
                    "· {} — {} in “{}”. {}",
                    task.title,
                    match task.status {
                        manager::ManagerTaskStatus::WaitingForDependency =>
                            "waiting on another assignment".to_string(),
                        manager::ManagerTaskStatus::Ready => "not started yet".to_string(),
                        manager::ManagerTaskStatus::Dispatched => "assignment sent".to_string(),
                        manager::ManagerTaskStatus::Running => "working".to_string(),
                        manager::ManagerTaskStatus::Blocked => "blocked".to_string(),
                        manager::ManagerTaskStatus::Failed => "failed".to_string(),
                        manager::ManagerTaskStatus::Ended => "implementation finished".to_string(),
                        manager::ManagerTaskStatus::Completed => "verified".to_string(),
                        manager::ManagerTaskStatus::Cancelled => "cancelled".to_string(),
                    },
                    terminal_name(task),
                    if owned.is_empty() {
                        if report.is_some() {
                            "Verification has not started.".to_string()
                        } else {
                            String::new()
                        }
                    } else {
                        verify::verdict(&owned).message().to_string()
                    }
                ));
            }
            lines
        }
        conversation::StatusQuery::ShowAgent(number) => match ordered.get(number - 1) {
            None => vec![format!(
                "There is no agent {number} in this plan — there {} {}.",
                if ordered.len() == 1 { "is" } else { "are" },
                ordered.len()
            )],
            Some(task) => {
                let (report, results) = records::assignment_outcome(&workspace, &task.id);
                let owned: Vec<verify::VerificationResult> = results.into_iter().cloned().collect();
                let mut lines = vec![
                    format!("Agent {number} — {}", task.role.label()),
                    format!("Task: {}", task.objective),
                    format!(
                        "Runtime: {}",
                        runtime_display_name(&task.routing.selected_runtime_id)
                    ),
                    format!("Terminal: {}", terminal_name(task)),
                    format!("Prompt version: {}", task.prompt_version),
                ];
                if let Some(report) = report {
                    lines.push(format!(
                        "It reported {} file(s) changed and {} command(s) run. That is its account, not a check.",
                        report.files_changed.len(),
                        report.commands_run.len()
                    ));
                }
                lines.push(verify::verdict(&owned).message().to_string());
                lines
            }
        },
        conversation::StatusQuery::WhyThisRuntime => ordered
            .iter()
            .map(|task| {
                format!(
                    "· {} runs on {} — {}",
                    task.title,
                    runtime_display_name(&task.routing.selected_runtime_id),
                    task.routing.selected_runtime_reason
                )
            })
            .collect(),
        conversation::StatusQuery::WhatPromptWasSent => {
            let mut lines = Vec::new();
            for task in ordered {
                let sent = workspace.manager_dispatches.iter().any(|entry| {
                    entry.manager_task_id == task.id
                        && entry.status == manager::PromptDispatchStatus::Dispatched
                });
                lines.push(format!(
                    "{} — prompt version {}{}:",
                    task.title,
                    task.prompt_version,
                    if sent {
                        ", submitted to its terminal"
                    } else {
                        ", not sent yet"
                    }
                ));
                lines.push(format!("```\n{}\n```", task.generated_prompt));
            }
            lines.push(
                "It is also in that terminal's own scrollback, exactly as it was pasted."
                    .to_string(),
            );
            lines
        }
        conversation::StatusQuery::DidChecksPass => {
            let results: Vec<&verify::VerificationResult> = workspace
                .verification_results
                .iter()
                .filter(|entry| entry.manager_request_id == request_id)
                .collect();
            if results.is_empty() {
                vec![
                    "Nothing has been checked yet, so I cannot tell you. I will not repeat an agent's claim to you as though it were a result."
                        .to_string(),
                ]
            } else {
                let mut lines = vec!["What FlagForge AI actually ran:".to_string()];
                for result in results {
                    lines.push(format!(
                        "· {} — {:?}. {}",
                        result.command, result.status, result.summary
                    ));
                }
                lines
            }
        }
        conversation::StatusQuery::HowDoIRunIt => {
            let commands: Vec<String> = workspace
                .verification_results
                .iter()
                .filter(|entry| {
                    entry.manager_request_id == request_id
                        && entry.status == verify::VerificationStatus::Passed
                })
                .map(|entry| entry.command.clone())
                .collect();
            let instructions = workspace
                .projects
                .iter()
                .find(|project| project.id == request.project_id)
                .and_then(|project| validate_project_path(&project.canonical_path).ok())
                .map(|root| {
                    verify::run_instructions(
                        &context::build(&root, &request.user_request, &ContextLimits::default()),
                        &commands,
                    )
                });
            match instructions {
                Some(instructions) if instructions.confirmed => {
                    let mut lines = vec![format!(
                        "How to run this {} project:",
                        instructions.project_kind
                    )];
                    for (number, step) in instructions.steps.iter().enumerate() {
                        lines.push(format!("{}. {step}", number + 1));
                    }
                    lines
                }
                _ => vec![
                    verify::run_instructions(
                        &ProjectContext {
                            project_path: String::new(),
                            project_name: String::new(),
                            languages: Vec::new(),
                            frameworks: Vec::new(),
                            git: Default::default(),
                            important_files: Vec::new(),
                            limited_file_tree: Vec::new(),
                            tree_truncated: false,
                            likely_build_commands: Vec::new(),
                            likely_test_commands: Vec::new(),
                            relevant_files: Vec::new(),
                            context_warnings: Vec::new(),
                            total_entries_scanned: 0,
                            is_large_project: false,
                            relevance_confidence_low: false,
                            total_context_chars: 0,
                            context_limit_reached: false,
                            limits: Default::default(),
                        },
                        &[],
                    )
                    .note,
                ],
            }
        }
    };

    Ok(vec![say(lines.join("\n"), 0)])
}

/// The commander's plan message: exactly what would start, in full.
///
/// Stated before approval rather than discovered afterwards, because the whole
/// point of an approval step is that the person read what they were approving.
fn plan_message(app: &AppHandle, proposal: &manager::ManagerProposal) -> String {
    let workspace = load_workspace(app).ok();
    let planning_only = workspace.as_ref().is_some_and(|workspace| {
        configuration_for(workspace, &proposal.request.workspace_configuration_id).is_ok_and(
            |configuration| configuration.product_mode == workspaces::ProductMode::ProofSwarm,
        )
    });
    if planning_only {
        return manager::swarm_plan(proposal, &|runtime_id| runtime_display_name(runtime_id));
    }
    let allocation = workspace
        .as_ref()
        .and_then(|workspace| allocation_for(app, workspace, &proposal.request, &proposal.graph));
    format!(
        "{}\n\nNothing starts until you approve it.",
        manager::commander_plan(proposal, allocation.as_ref(), &|runtime_id| {
            runtime_display_name(runtime_id)
        })
    )
}

/// Opens or continues the conversation with one message from the user.
#[tauri::command]
async fn send_manager_message(
    app: AppHandle,
    workspace_configuration_id: String,
    text: String,
) -> Result<ConversationView, String> {
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() {
        return Err("There is nothing to send.".to_string());
    }
    if trimmed.chars().count() > MAX_MESSAGE_CHARS {
        return Err(format!(
            "That message is {} characters. The limit is {MAX_MESSAGE_CHARS}.",
            trimmed.chars().count()
        ));
    }

    // Everything the user typed crosses into storage here, so it is scrubbed
    // here — before it is written, quoted back, or put into a prompt.
    let (clean, redacted) = conversation::scrub_secrets(&trimmed);

    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;
    let workspace = load_workspace(&app)?;
    let planning_only = configuration_for(&workspace, &workspace_configuration_id)?.product_mode
        == workspaces::ProductMode::ProofSwarm;
    let live = workspace
        .manager_requests
        .iter()
        .find(|entry| {
            Some(&entry.id) == conversation.active_request_id.as_ref()
                && entry.status != manager::ManagerRequestStatus::Cancelled
        })
        .cloned();
    let work_started = !planning_only
        && live.as_ref().is_some_and(|request| {
            matches!(
                request.status,
                manager::ManagerRequestStatus::Approved
                    | manager::ManagerRequestStatus::Dispatching
                    | manager::ManagerRequestStatus::Running
            )
        });
    let intent = conversation::read_message(&clean, live.is_some(), work_started);

    let mut messages = vec![conversation::message(
        &conversation.id,
        conversation.active_request_id.as_deref(),
        conversation::MessageAuthor::User,
        intent.message_type,
        clean.clone(),
        0,
    )];
    if redacted {
        messages.push(conversation::message(
            &conversation.id,
            conversation.active_request_id.as_deref(),
            conversation::MessageAuthor::System,
            conversation::ConversationMessageType::Warning,
            "Something in that message looked like a credential, so FlagForge AI replaced it before storing or sending anything.",
            1,
        ));
    }

    // Constraints are additive and stated back, so nothing is applied silently.
    for constraint in &intent.constraints {
        if !conversation.active_constraints.contains(constraint) {
            conversation.active_constraints.push(constraint.clone());
        }
    }
    if let Some(maximum) = intent.maximum_agents {
        conversation.maximum_agents = Some(maximum);
    }

    // A question about work that exists is answered from the records, before
    // anything considers re-planning. "Did the tests pass?" has a real answer
    // sitting in the verification rows; replying with a second team would be
    // both wrong and expensive.
    if let Some(query) = live
        .as_ref()
        .and(conversation::read_status_query(&clean).as_ref())
        .cloned()
    {
        let answered = matches!(query, conversation::StatusQuery::StopAllAgents);
        let extra = answer_status_query(&app, &conversation, query, messages.len()).await?;
        if !extra.is_empty() {
            messages.extend(extra);
            if answered {
                conversation.status = conversation::ConversationStatus::Idle;
                conversation.active_request_id = None;
            }
            save_conversation(&app, &conversation, messages)?;
            return conversation_view(&app, &workspace_configuration_id).await;
        }
    }

    // An error against work already running is a correction to whoever owns it,
    // not a new team. Everything else re-plans.
    if intent.kind == conversation::FollowUpKind::ErrorReport
        && work_started
        && !intent.expands_scope
    {
        let extra = handle_correction(&app, &mut conversation, &clean, messages.len()).await?;
        messages.extend(extra);
        save_conversation(&app, &conversation, messages)?;
        return conversation_view(&app, &workspace_configuration_id).await;
    }

    if intent.kind == conversation::FollowUpKind::Question && !work_started {
        messages.push(conversation::message(
            &conversation.id,
            conversation.active_request_id.as_deref(),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ClarificationQuestion,
            "I can only answer by planning. Tell me what you want changed and I will show you the team and the assignments before anything starts.",
            messages.len(),
        ));
        save_conversation(&app, &conversation, messages)?;
        return conversation_view(&app, &workspace_configuration_id).await;
    }

    // A follow-up before approval re-plans the same goal with the new sentence
    // folded in, rather than opening a second request the user has to manage.
    let goal = match (&live, intent.kind) {
        (Some(request), conversation::FollowUpKind::Revision)
        | (Some(request), conversation::FollowUpKind::Constraint)
        | (Some(request), conversation::FollowUpKind::ErrorReport) => {
            format!("{}\n\nAlso: {}", request.user_request, clean)
        }
        _ => clean.clone(),
    };
    let revising = live.is_some() && intent.kind != conversation::FollowUpKind::NewRequest;

    let constraints = manager::ManagerConstraints {
        protected_paths: conversation
            .active_constraints
            .iter()
            .filter_map(|entry| entry.strip_prefix("Do not change "))
            .map(|entry| entry.trim_end_matches('.').to_string())
            .chain(
                live.as_ref()
                    .map(|request| request.constraints.protected_paths.clone())
                    .unwrap_or_default(),
            )
            .collect::<std::collections::BTreeSet<String>>()
            .into_iter()
            .collect(),
        preferred_runtime_ids: intent.preferred_runtime_ids.clone(),
        require_independent_review: None,
        require_tests: None,
    };

    // Cancel the plan being replaced, so two live proposals never exist at once.
    if let Some(previous) = live.as_ref().filter(|_| revising) {
        let previous_id = previous.id.clone();
        cancel_manager_brain(app.clone(), previous_id.clone())
            .await
            .ok();
        with_workspace(&app, |workspace| {
            if let Some(entry) = workspace
                .manager_requests
                .iter_mut()
                .find(|entry| entry.id == previous_id)
            {
                if entry.status == manager::ManagerRequestStatus::Proposed
                    || entry.status == manager::ManagerRequestStatus::Analyzing
                {
                    entry.status = manager::ManagerRequestStatus::Cancelled;
                }
            }
            Ok(())
        })?;
    }

    let proposal = start_manager_brain(
        app.clone(),
        workspace_configuration_id.clone(),
        ManagerBrainRequestInput {
            user_request: goal.clone(),
            constraints,
            maximum_agents: conversation.maximum_agents,
            budget_preference: conversation.selected_quality_preference,
            intelligence: conversation.selected_manager_runtime,
            model_preference: conversation.selected_manager_model_preference,
        },
    )
    .await?;

    let total_terminals = configuration_for(&load_workspace(&app)?, &workspace_configuration_id)
        .map(|configuration| configuration.terminals.len())
        .unwrap_or(0);

    conversation.active_request_id = Some(proposal.request.id.clone());
    conversation.current_goal = goal;
    conversation.status = conversation::ConversationStatus::Planning;

    if revising {
        messages.push(conversation::message(
            &conversation.id,
            Some(&proposal.request.id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ProposalRevision,
            if intent.expands_scope {
                "That adds work beyond what we had planned, so I have re-planned the whole request. Nothing starts until you approve it."
                    .to_string()
            } else {
                "I folded that into the existing request rather than starting a second one, and re-planned it as one piece of work."
                    .to_string()
            },
            messages.len(),
        ));
    }

    messages.push(conversation::message(
        &conversation.id,
        Some(&proposal.request.id),
        conversation::MessageAuthor::Manager,
        conversation::ConversationMessageType::ManagerSummary,
        proposal_summary(&proposal, total_terminals),
        messages.len(),
    ));
    if proposal.refinement.clarification_required {
        // No proposal message, so no approval controls: the only thing on
        // screen is the question.
        messages.push(conversation::message(
            &conversation.id,
            Some(&proposal.request.id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ClarificationQuestion,
            proposal
                .refinement
                .clarification_questions
                .first()
                .map(|question| question.question.clone())
                .unwrap_or_else(|| "I need one detail before planning.".to_string()),
            messages.len(),
        ));
    } else {
        messages.push(conversation::message(
            &conversation.id,
            Some(&proposal.request.id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::Proposal,
            plan_message(&app, &proposal),
            messages.len(),
        ));
    }

    save_conversation(&app, &conversation, messages)?;
    conversation_view(&app, &workspace_configuration_id).await
}

/// Remote clients use the same Manager entry point as the desktop composer.
/// The response is converted to JSON here so the relay layer never needs to
/// know the renderer-only ConversationView type.
pub(crate) async fn remote_send_manager_message(
    app: AppHandle,
    workspace_configuration_id: String,
    text: String,
) -> Result<serde_json::Value, String> {
    let view = send_manager_message(app, workspace_configuration_id, text).await?;
    serde_json::to_value(view).map_err(|_| "Could not encode the Manager response.".to_string())
}

/// A bounded correction to the assignment that already owns the work.
///
/// Never a new agent and never a new team: the responsible assignment gets its
/// prompt replaced with a correction that restates the original criteria, adds
/// a regression criterion, and is dispatched through the ordinary dispatcher
/// under the ordinary rules.
async fn handle_correction(
    app: &AppHandle,
    conversation: &mut conversation::ManagerConversation,
    report: &str,
    index: usize,
) -> Result<Vec<conversation::ManagerConversationMessage>, String> {
    let Some(request_id) = conversation.active_request_id.clone() else {
        return Ok(Vec::new());
    };
    let workspace = load_workspace(app)?;
    let (_, graph) = load_plan(&workspace, &request_id)?;

    let most_recent = workspace
        .manager_dispatches
        .iter()
        .filter(|entry| {
            entry.manager_request_id == request_id
                && entry.status == manager::PromptDispatchStatus::Dispatched
        })
        .max_by_key(|entry| entry.dispatched_at.unwrap_or(entry.created_at))
        .map(|entry| entry.manager_task_id.clone());

    let Some(task) = manager::responsible_task(&graph, report, most_recent.as_deref()) else {
        return Ok(vec![conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::Failure,
            "I could not tell which assignment that belongs to. Tell me which part is broken and I will correct that one.",
            index,
        )]);
    };
    let task_id = task.id.clone();
    let title = task.title.clone();
    let attempt = task.prompt_version + 1;
    let prompt = manager::correction_prompt(task, report, attempt);
    let quality = manager::check_prompt(&prompt);

    conversation
        .summary
        .unresolved_errors
        .push(report.lines().next().unwrap_or("").to_string());

    with_workspace(app, |workspace| {
        let (_, mut graph) = load_plan(workspace, &request_id)?;
        if let Some(entry) = graph.tasks.iter_mut().find(|entry| entry.id == task_id) {
            entry.generated_prompt = prompt.clone();
            // A new version, so the duplicate-dispatch gate lets it through
            // once and exactly once.
            entry.prompt_version = attempt;
            entry.prompt_quality = quality.clone();
            entry.acceptance_criteria.push(
                "The reported problem no longer occurs, and nothing that already worked regressed."
                    .to_string(),
            );
            entry.status = manager::ManagerTaskStatus::Ready;
        }
        store_graph(workspace, graph);
        workspace.manager_events.push(manager::event(
            &request_id,
            Some(&task_id),
            manager::ManagerEventType::PromptsGenerated,
            "A correction was written for this assignment.".to_string(),
            0,
        ));
        Ok(())
    })?;

    let mode = conversation.autonomy_mode;
    Ok(vec![conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::Manager,
        conversation::ConversationMessageType::ExecutionUpdate,
        format!(
            "That belongs to “{title}”, so I corrected that assignment rather than adding an agent. \
             The original acceptance criteria stay attached and I added one for the regression. {}",
            if mode.may_dispatch_correction() {
                "It is inside the plan you already approved, so I will send the correction to that terminal."
            } else {
                "You are in manual mode, so it is waiting for you to send it."
            }
        ),
        index,
    )])
}

/// A dry run of allocation, for the approval summary.
///
/// Pure with respect to the workspace: it decides and reports, and creates
/// nothing. What the user reads before approving is what approval then does.
fn allocation_preview(
    app: &AppHandle,
    workspace: &records::Workspace,
    state: &ManagerState,
) -> Option<execute::AllocationPlan> {
    let request = state.request.as_ref()?;
    if request.status != manager::ManagerRequestStatus::Proposed {
        return None;
    }
    allocation_for(app, workspace, request, state.graph.as_ref()?)
}

/// What allocation would decide for one plan, without changing anything.
fn allocation_for(
    app: &AppHandle,
    workspace: &records::Workspace,
    request: &manager::ManagerRequest,
    graph: &manager::ManagerTaskGraph,
) -> Option<execute::AllocationPlan> {
    let configuration = configuration_for(workspace, &request.workspace_configuration_id).ok()?;
    let ready: Vec<String> = runtime::detect_all()
        .into_iter()
        .filter(|entry| entry.readiness == runtime::RuntimeReadiness::Ready)
        .map(|entry| entry.runtime_id)
        .collect();
    let states = terminal_states(app, workspace, &configuration, &request.id);

    Some(execute::plan_allocations(
        graph,
        &execute::AllocationContext {
            configuration: &configuration,
            terminal_states: &states,
            ready_runtime_ids: &ready,
            live_sessions_total: session_manager(app).live_count(),
            live_sessions_in_workspace: session_manager(app)
                .live_in_workspace(&configuration.id)
                .len(),
        },
    ))
}

/// Whether a live session is sitting on a question only the user may answer.
///
/// Read from the session's own bounded output copy. Nothing is stored, nothing
/// is shown, and nothing is answered — the single use is to refuse to write.
fn cli_awaiting_user(app: &AppHandle, session_id: Option<&str>) -> bool {
    let Some(session_id) = session_id else {
        return false;
    };
    session_manager(app)
        .captured_output(session_id)
        .is_some_and(|(output, _)| {
            let tail = tail_of(&output);
            output_mentions(&tail, PERMISSION_MARKERS) || output_mentions(&tail, AUTH_MARKERS)
        })
}

/// The runtime's own display name, for a message the user reads.
fn runtime_display_name(runtime_id: &str) -> String {
    runtime::detect_all()
        .into_iter()
        .find(|entry| entry.runtime_id == runtime_id)
        .map(|entry| entry.display_name)
        .unwrap_or_else(|| runtime_id.to_string())
}

/// What every terminal in this workspace is doing, as allocation sees it.
///
/// Anything not plainly idle is left alone. "Unclear" counts as busy on
/// purpose: the cost of guessing wrong is typing a three-kilobyte prompt into
/// somebody's shell.
fn terminal_states(
    app: &AppHandle,
    workspace: &records::Workspace,
    configuration: &workspaces::WorkspaceConfiguration,
    request_id: &str,
) -> Vec<(String, execute::TerminalState)> {
    let sessions = session_manager(app);
    let brain_terminals: Vec<String> = workspace
        .manager_brain_sessions
        .iter()
        .filter_map(|session| session.terminal_configuration_id.clone())
        .collect();

    configuration
        .terminals
        .iter()
        .map(|terminal| {
            let state = if brain_terminals.contains(&terminal.id) {
                execute::TerminalState::ManagerBrain
            } else if workspace.manager_dispatches.iter().any(|entry| {
                entry.terminal_configuration_id == terminal.id
                    && entry.manager_request_id != request_id
                    && entry.status != manager::PromptDispatchStatus::Cancelled
            }) {
                execute::TerminalState::OwnedByAssignment
            } else if let Some(live) = sessions.session_for_terminal(&terminal.id) {
                // A CLI sitting on a login or a permission prompt is the worst
                // possible place to paste an assignment into.
                match sessions.captured_output(&live.id) {
                    Some((output, _))
                        if output_mentions(&output, AUTH_MARKERS)
                            || output_mentions(&output, PERMISSION_MARKERS) =>
                    {
                        execute::TerminalState::NeedsAttention
                    }
                    // A live session FlagForge AI did not start for this request
                    // is somebody's work, whoever started it.
                    _ => execute::TerminalState::Busy,
                }
            } else {
                execute::TerminalState::Free
            };
            (terminal.id.clone(), state)
        })
        .collect()
}

/// Gives every approved assignment a terminal, creating only the shortfall.
///
/// Rust resolves the workspace, the project, the runtime, the name and the
/// ownership. The renderer supplies a request id and nothing else — it cannot
/// name a path, a runtime, a pane or an argument, which is what keeps terminal
/// creation from becoming an arbitrary-process primitive.
/// `approving` is true only for the call that *is* the approval, which happens
/// while the request is still `Proposed`. Without it the gate below refused the
/// very call approval makes, so approving a plan always failed with "this plan
/// has not been approved yet" and no plan could ever start.
fn allocate_worker_terminals(
    app: &AppHandle,
    request_id: &str,
    approving: bool,
) -> Result<execute::AllocationPlan, String> {
    let workspace = load_workspace(app)?;
    let (request, graph) = load_plan(&workspace, request_id)?;

    if let Some(reason) = execute::allocation_block(request.status, approving) {
        return Err(reason);
    }
    let configuration = configuration_for(&workspace, &request.workspace_configuration_id)?;

    let runtimes = runtime::detect_all();
    let ready: Vec<String> = runtimes
        .iter()
        .filter(|entry| entry.readiness == runtime::RuntimeReadiness::Ready)
        .map(|entry| entry.runtime_id.clone())
        .collect();
    let states = terminal_states(app, &workspace, &configuration, request_id);

    let plan = execute::plan_allocations(
        &graph,
        &execute::AllocationContext {
            configuration: &configuration,
            terminal_states: &states,
            ready_runtime_ids: &ready,
            live_sessions_total: session_manager(app).live_count(),
            live_sessions_in_workspace: session_manager(app)
                .live_in_workspace(&configuration.id)
                .len(),
        },
    );

    // Nothing partial. A plan that does not fit starts nothing at all.
    if let Some(problem) = plan.capacity_problem.clone() {
        return Err(problem);
    }

    let created: Vec<(String, execute::TerminalAllocationDecision)> = plan
        .decisions
        .iter()
        .filter(|decision| decision.allocation_type == execute::AllocationType::CreatedNew)
        .enumerate()
        .map(|(index, decision)| {
            (
                format!("trm_{}_{}_{index}", configuration.id, store::now_millis()),
                decision.clone(),
            )
        })
        .collect();

    let decisions = plan.decisions.clone();
    let configuration_id = configuration.id.clone();
    with_workspace(app, |workspace| {
        let Some(saved) = workspace
            .workspace_configurations
            .iter_mut()
            .find(|entry| entry.id == configuration_id)
        else {
            return Err("That workspace is no longer saved.".to_string());
        };

        let mut new_ids = created.iter();
        let mut assignments: Vec<(String, String, bool)> = Vec::new();

        for decision in &decisions {
            match decision.allocation_type {
                execute::AllocationType::ReusedExisting => {
                    if let Some(terminal) = decision.selected_terminal_configuration_id.clone() {
                        // The pane has to say what it is really running. A
                        // reused pane kept whatever runtime it was configured
                        // with — often none at all — so the Terminals tab
                        // showed an unassigned pane while a Codex session ran
                        // inside it.
                        if let Some(pane) = saved
                            .terminals
                            .iter_mut()
                            .find(|entry| entry.id == terminal)
                        {
                            pane.runtime_id = Some(decision.requested_runtime.clone());
                            // Only a pane the user never named themselves is
                            // renamed: a default "Terminal 3" becomes the
                            // assignment, and anything they chose is left be.
                            if pane
                                .display_name
                                .trim_start_matches("Terminal ")
                                .parse::<u32>()
                                .is_ok()
                            {
                                pane.display_name = decision.display_name.clone();
                            }
                            saved.updated_at = store::now_millis();
                        }
                        assignments.push((decision.assignment_id.clone(), terminal, false));
                    }
                }
                execute::AllocationType::CreatedNew => {
                    let Some((id, _)) = new_ids.next() else {
                        continue;
                    };
                    let position = saved.terminals.len() as u32;
                    saved.terminals.push(workspaces::TerminalConfiguration {
                        id: id.clone(),
                        pane_id: format!("pane_{position}"),
                        position,
                        // The runtime the assignment was routed to, from the
                        // plan — never from the renderer.
                        runtime_id: Some(decision.requested_runtime.clone()),
                        role: None,
                        display_name: decision.display_name.clone(),
                        // Nothing starts because a pane exists.
                        auto_start: false,
                        // An allocated pane runs in the project, like the rest.
                        working_dir: None,
                        created_at: store::now_millis(),
                    });
                    saved.layout.terminal_count = saved.terminals.len() as u32;
                    saved.updated_at = store::now_millis();
                    assignments.push((decision.assignment_id.clone(), id.clone(), true));
                }
                _ => {}
            }
        }

        // The graph is the record of where each assignment runs, so it is
        // written back rather than recomputed later.
        let (_, mut graph) = load_plan(workspace, request_id)?;
        for (assignment, terminal, was_created) in &assignments {
            if let Some(task) = graph.tasks.iter_mut().find(|task| &task.id == assignment) {
                task.assigned_terminal_configuration_id = Some(terminal.clone());
            }
            if *was_created {
                workspace.manager_events.push(manager::event(
                    request_id,
                    Some(assignment),
                    manager::ManagerEventType::SessionStartRequested,
                    format!("Created a terminal for this assignment: {terminal}."),
                    0,
                ));
            }
        }
        store_graph(workspace, graph);
        Ok(())
    })?;

    Ok(plan)
}

/// Allocates, launches, waits for readiness, writes the prompt and submits it.
///
/// One command for the whole path, because every step's failure mode is the
/// next step's precondition. The renderer names a request and an assignment;
/// Rust resolves the terminal, the runtime, the flags, the session and the
/// prompt from records it wrote itself.
#[tauri::command]
async fn execute_manager_assignment(
    app: AppHandle,
    request_id: String,
    task_id: String,
) -> Result<manager::PromptDispatchRecord, String> {
    let workspace = load_workspace(&app)?;
    let (_, graph) = load_plan(&workspace, &request_id)?;
    let (request, _) = load_plan(&workspace, &request_id)?;
    ensure_request_execution_allowed(&workspace, &request)?;
    let task = graph
        .tasks
        .iter()
        .find(|task| task.id == task_id)
        .cloned()
        .ok_or_else(|| "That assignment is not part of this plan.".to_string())?;

    if task.assigned_terminal_configuration_id.is_none() {
        allocate_worker_terminals(&app, &request_id, false)?;
    }

    // Start the session if this assignment has none yet. `launch_manager_agent`
    // owns every check that matters — approval, ownership, and the flags.
    let has_session = {
        let workspace = load_workspace(&app)?;
        let (_, graph) = load_plan(&workspace, &request_id)?;
        graph
            .tasks
            .iter()
            .find(|entry| entry.id == task_id)
            .and_then(|entry| entry.assigned_terminal_configuration_id.clone())
            .and_then(|terminal| session_manager(&app).session_for_terminal(&terminal))
            .is_some()
    };
    if !has_session {
        launch_manager_agent(app.clone(), request_id.clone(), task_id.clone()).await?;
    }

    dispatch_manager_prompt(app, request_id, task_id, false)
}

/// Approves the plan and starts only the assignments with nothing to wait for.
#[tauri::command]
async fn approve_manager_proposal(
    app: AppHandle,
    workspace_configuration_id: String,
    shared_folder_acknowledged: bool,
) -> Result<ConversationView, String> {
    ensure_workspace_execution_allowed(&load_workspace(&app)?, &workspace_configuration_id)?;
    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;
    let request_id = conversation
        .active_request_id
        .clone()
        .ok_or_else(|| "There is no plan to approve.".to_string())?;

    // The panes that existed before approval, so the ones it creates can be
    // named exactly rather than guessed at from their titles.
    let panes_before: Vec<String> = {
        let workspace = load_workspace(&app)?;
        configuration_for(&workspace, &workspace_configuration_id)
            .map(|configuration| {
                configuration
                    .terminals
                    .iter()
                    .map(|terminal| terminal.id.clone())
                    .collect()
            })
            .unwrap_or_default()
    };

    approve_manager_plan(app.clone(), request_id.clone(), shared_folder_acknowledged)?;

    let graph = {
        let workspace = load_workspace(&app)?;
        load_plan(&workspace, &request_id)?.1
    };
    let starting: Vec<manager::ManagerTask> = graph
        .tasks
        .iter()
        .filter(|task| task.dependencies.is_empty())
        .cloned()
        .collect();
    let waiting = graph.tasks.len() - starting.len();

    // What approval created, read back from the saved workspace rather than
    // from what the plan hoped for.
    let (created_names, created_by_runtime) = {
        let workspace = load_workspace(&app)?;
        let (_, graph) = load_plan(&workspace, &request_id)?;
        // Which panes approval really made: the ones that were not there
        // before it ran. A reused pane is renamed to its assignment too, so its
        // title alone would have reported every reuse as a creation.
        let created_ids: Vec<String> = configuration_for(&workspace, &workspace_configuration_id)
            .map(|configuration| {
                configuration
                    .terminals
                    .iter()
                    .map(|terminal| terminal.id.clone())
                    .filter(|id| !panes_before.contains(id))
                    .collect()
            })
            .unwrap_or_default();
        let configuration =
            configuration_for(&workspace, &conversation.workspace_configuration_id)?;
        let mut names: Vec<String> = Vec::new();
        let mut by_runtime: Vec<(String, usize)> = Vec::new();
        for terminal in &configuration.terminals {
            let Some(owner) = graph.tasks.iter().find(|task| {
                task.assigned_terminal_configuration_id.as_deref() == Some(terminal.id.as_str())
            }) else {
                continue;
            };
            // Created for this plan, not merely renamed for it. A reused pane
            // is renamed to its assignment too, so the name alone would have
            // reported every reuse as a creation.
            if created_ids.contains(&terminal.id) {
                names.push(terminal.display_name.clone());
                let runtime = owner.routing.selected_runtime_id.clone();
                match by_runtime.iter_mut().find(|(id, _)| id == &runtime) {
                    Some((_, count)) => *count += 1,
                    None => by_runtime.push((runtime, 1)),
                }
            }
        }
        (names, by_runtime)
    };

    let mut failures = Vec::new();
    for task in &starting {
        if let Err(reason) =
            launch_manager_agent(app.clone(), request_id.clone(), task.id.clone()).await
        {
            failures.push(format!("{}: {reason}", task.title));
        }
    }

    conversation.status = conversation::ConversationStatus::Running;

    // One line per real operational event, in the order they happened. A single
    // lump message hides which step a plan actually reached, and "Working…" on
    // its own tells the user nothing they can act on.
    let mut messages = vec![conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::Manager,
        conversation::ConversationMessageType::ExecutionUpdate,
        "Plan approved.",
        0,
    )];
    let say = |content: String, messages: &mut Vec<conversation::ManagerConversationMessage>| {
        let index = messages.len();
        messages.push(conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ExecutionUpdate,
            content,
            index,
        ));
    };

    // What approval really did to the workspace, counted rather than promised.
    for (runtime_id, count) in &created_by_runtime {
        say(
            format!(
                "Creating {count} visible {} terminal{}.",
                runtime_display_name(runtime_id),
                if *count == 1 { "" } else { "s" }
            ),
            &mut messages,
        );
    }
    for name in &created_names {
        say(format!("{name} terminal created."), &mut messages);
    }
    let reused = starting.len().saturating_sub(created_names.len());
    if reused > 0 {
        say(
            format!(
                "Reusing {reused} terminal{} that {} already idle.",
                if reused == 1 { "" } else { "s" },
                if reused == 1 { "was" } else { "were" }
            ),
            &mut messages,
        );
    }
    for task in &starting {
        say(
            format!(
                "Starting {} for \u{201c}{}\u{201d}.",
                runtime_display_name(&task.routing.selected_runtime_id),
                task.title
            ),
            &mut messages,
        );
    }
    if !starting.is_empty() {
        say(
            "Waiting for each CLI to become ready. I submit every assignment myself \u{2014} you never copy a prompt or press Enter. Each CLI still asks you for its own permissions, and I never answer those."
                .to_string(),
            &mut messages,
        );
    }
    if waiting > 0 {
        say(
            format!(
                "{waiting} assignment{} waiting on a prerequisite. Nothing downstream starts because a process exited \u{2014} it starts when the work before it has been checked.",
                if waiting == 1 { " is" } else { "s are" }
            ),
            &mut messages,
        );
    }
    if !failures.is_empty() {
        messages.push(conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::System,
            conversation::ConversationMessageType::Failure,
            format!("Some sessions could not start: {}", failures.join("; ")),
            messages.len(),
        ));
    }

    save_conversation(&app, &conversation, messages)?;
    conversation_view(&app, &workspace_configuration_id).await
}

/// Approves exactly the ProofSwarm proposal version the renderer reviewed.
///
/// This is intentionally not a branch of the worker approval flow: it never
/// allocates terminals, launches a process, writes a prompt, or starts checks.
#[tauri::command]
async fn approve_swarm_proposal(
    app: AppHandle,
    workspace_configuration_id: String,
    request_id: String,
    proposal_version: u32,
) -> Result<ConversationView, String> {
    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;

    with_workspace(&app, |workspace| {
        let configuration = configuration_for(workspace, &workspace_configuration_id)?;
        if configuration.product_mode != workspaces::ProductMode::ProofSwarm {
            return Err("That conversation belongs to ProofSpace.".to_string());
        }
        let (mut request, graph) = load_plan(workspace, &request_id)?;
        if request.workspace_configuration_id != workspace_configuration_id {
            return Err("That proposal belongs to a different conversation.".to_string());
        }
        let latest = workspace
            .swarm_proposals
            .iter()
            .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
            .max_by_key(|entry| entry.version)
            .cloned()
            .ok_or_else(|| "That ProofSwarm proposal is no longer saved.".to_string())?;
        if let Some(reason) = manager::swarm_approval_block(
            conversation.active_request_id.as_deref(),
            &request_id,
            proposal_version,
            request.status,
            &latest.manager_request_id,
            latest.version,
            latest.status,
        ) {
            return Err(reason.to_string());
        }
        if blocking_questions_open(workspace, &request_id) {
            return Err("Answer the Commander's blocking question first.".to_string());
        }
        let problems = manager::validate_swarm_graph(&graph);
        if !problems.is_empty() {
            return Err(problems.join(" "));
        }

        let now = store::now_millis();
        request.status = manager::ManagerRequestStatus::Approved;
        request.approved_at = Some(now);
        request.updated_at = now;
        workspace
            .manager_requests
            .retain(|entry| entry.id != request_id);
        workspace.manager_requests.push(request);
        if let Some(proposal) = workspace
            .swarm_proposals
            .iter_mut()
            .find(|entry| entry.id == latest.id)
        {
            proposal.status = manager::SwarmProposalStatus::Approved;
            proposal.approved_at = Some(now);
        }
        workspace.manager_events.push(manager::event(
            &request_id,
            None,
            manager::ManagerEventType::UserApproved,
            format!(
                "ProofSwarm proposal version {proposal_version} approved. Workspace preparation and launch remain explicit."
            ),
            0,
        ));
        Ok(())
    })?;

    conversation.status = conversation::ConversationStatus::Approved;
    let message = conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::Manager,
        conversation::ConversationMessageType::ExecutionUpdate,
        format!(
            "Proposal version {proposal_version} approved and saved. Prepare isolated workspaces next; approval started nothing."
        ),
        0,
    );
    save_conversation(&app, &conversation, vec![message])?;
    conversation_view(&app, &workspace_configuration_id).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmWorkspaceState {
    preview: Option<worktrees::PreparationPreview>,
    worktrees: Vec<worktrees::WorktreeRecord>,
    orphans: Vec<worktrees::OrphanWorktree>,
}

fn approved_swarm_proposal(
    workspace: &records::Workspace,
    workspace_configuration_id: &str,
) -> Result<manager::SwarmProposalRecord, String> {
    let configuration = configuration_for(workspace, workspace_configuration_id)?;
    if configuration.product_mode != workspaces::ProductMode::ProofSwarm {
        return Err("That workspace belongs to ProofSpace.".to_string());
    }
    workspace
        .swarm_proposals
        .iter()
        .filter(|entry| {
            entry.workspace_configuration_id == workspace_configuration_id
                && entry.status == manager::SwarmProposalStatus::Approved
        })
        .max_by_key(|entry| entry.version)
        .cloned()
        .ok_or_else(|| "Approve the current ProofSwarm proposal first.".to_string())
}

fn swarm_worktree_root(app: &AppHandle) -> Result<PathBuf, String> {
    app_data_file(app, "proofswarm/worktrees")
}

fn swarm_repository(
    workspace: &records::Workspace,
    proposal: &manager::SwarmProposalRecord,
) -> Result<PathBuf, String> {
    let project = workspace
        .projects
        .iter()
        .find(|entry| entry.id == proposal.request.project_id)
        .ok_or_else(|| "That proposal's project is no longer in FlagForge AI.".to_string())?;
    let selected = validate_project_path(&project.canonical_path)?;
    worktrees::repository_root(&selected)
}

/// Read-only preparation state. Orphan discovery never removes anything.
#[tauri::command]
fn swarm_workspace_state(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmWorkspaceState, String> {
    let workspace = load_workspace(&app)?;
    let proposal = approved_swarm_proposal(&workspace, &workspace_configuration_id).ok();
    let records: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .cloned()
        .collect();
    let Some(proposal) = proposal else {
        return Ok(SwarmWorkspaceState {
            preview: None,
            worktrees: records,
            orphans: Vec::new(),
        });
    };
    let repo = swarm_repository(&workspace, &proposal)?;
    let root = swarm_worktree_root(&app)?;
    let preview = worktrees::preview(&repo, &proposal, &records)?;
    let orphans = worktrees::scan_orphans(&repo, &root, &records)?;
    Ok(SwarmWorkspaceState {
        preview: Some(preview),
        worktrees: records,
        orphans,
    })
}

/// Records the person's exact decision to use the displayed HEAD while their
/// primary checkout is dirty. FlagForge AI never changes those files itself.
#[tauri::command]
fn acknowledge_swarm_dirty_checkout(
    app: AppHandle,
    workspace_configuration_id: String,
    proposal_id: String,
    proposal_version: u32,
    base_commit: String,
) -> Result<SwarmWorkspaceState, String> {
    let workspace = load_workspace(&app)?;
    let proposal = approved_swarm_proposal(&workspace, &workspace_configuration_id)?;
    if proposal.id != proposal_id || proposal.version != proposal_version {
        return Err("That proposal or its displayed base commit is stale.".to_string());
    }
    let repo = swarm_repository(&workspace, &proposal)?;
    let records: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .cloned()
        .collect();
    let preview = worktrees::preview(&repo, &proposal, &records)?;
    if preview.base_commit != base_commit {
        return Err("HEAD changed. Review the dirty checkout again.".to_string());
    }
    let acknowledgement = worktrees::DirtyCheckoutAcknowledgement {
        workspace_configuration_id: workspace_configuration_id.clone(),
        proposal_id,
        proposal_version,
        base_commit,
        dirty_files: preview.dirty_files,
        acknowledged_at: store::now_millis(),
    };
    with_workspace(&app, |workspace| {
        workspace
            .swarm_dirty_acknowledgements
            .retain(|entry| entry.workspace_configuration_id != workspace_configuration_id);
        workspace.swarm_dirty_acknowledgements.push(acknowledgement);
        Ok(())
    })?;
    swarm_workspace_state(app, workspace_configuration_id)
}

/// Creates isolated Git worktrees for the exact approved proposal. No runtime
/// session is created and no prompt is submitted here.
#[tauri::command]
fn prepare_swarm_workspaces(
    app: AppHandle,
    workspace_configuration_id: String,
    proposal_id: String,
    proposal_version: u32,
) -> Result<SwarmWorkspaceState, String> {
    let workspace = load_workspace(&app)?;
    let proposal = approved_swarm_proposal(&workspace, &workspace_configuration_id)?;
    if proposal.id != proposal_id || proposal.version != proposal_version {
        return Err("That proposal is stale. Review and approve the current version.".to_string());
    }
    let repo = swarm_repository(&workspace, &proposal)?;
    let root = swarm_worktree_root(&app)?;
    let existing: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .cloned()
        .collect();
    let acknowledgement = workspace.swarm_dirty_acknowledgements.iter().find(|entry| {
        entry.workspace_configuration_id == workspace_configuration_id
            && entry.proposal_id == proposal.id
            && entry.proposal_version == proposal.version
    });
    let created = worktrees::prepare(&repo, &root, &proposal, acknowledgement, &existing)?;
    let rollback = created.clone();
    if let Err(error) = with_workspace(&app, |workspace| {
        workspace.swarm_worktrees.extend(created);
        workspace.manager_events.push(manager::event(
            &proposal.manager_request_id,
            None,
            manager::ManagerEventType::UserApproved,
            "Prepared isolated Git worktrees. No worker process or prompt was started.",
            0,
        ));
        Ok(())
    }) {
        for mut record in rollback {
            let _ = worktrees::cleanup(&repo, &root, &mut record, true);
        }
        return Err(error);
    }
    swarm_workspace_state(app, workspace_configuration_id)
}

#[tauri::command]
fn cleanup_swarm_worktree(
    app: AppHandle,
    workspace_configuration_id: String,
    worktree_id: String,
    confirm_unmerged: bool,
) -> Result<SwarmWorkspaceState, String> {
    let workspace = load_workspace(&app)?;
    let proposal = approved_swarm_proposal(&workspace, &workspace_configuration_id)?;
    let repo = swarm_repository(&workspace, &proposal)?;
    let root = swarm_worktree_root(&app)?;
    let mut record = workspace
        .swarm_worktrees
        .iter()
        .find(|entry| entry.id == worktree_id)
        .cloned()
        .ok_or_else(|| "That worktree is not recorded.".to_string())?;
    if record.workspace_configuration_id != workspace_configuration_id {
        return Err("That worktree belongs to another swarm.".to_string());
    }
    worktrees::cleanup(&repo, &root, &mut record, confirm_unmerged)?;
    with_workspace(&app, |workspace| {
        let stored = workspace
            .swarm_worktrees
            .iter_mut()
            .find(|entry| entry.id == worktree_id)
            .ok_or_else(|| "That worktree is no longer recorded.".to_string())?;
        *stored = record;
        Ok(())
    })?;
    swarm_workspace_state(app, workspace_configuration_id)
}

#[tauri::command]
fn archive_swarm_orphan(
    app: AppHandle,
    workspace_configuration_id: String,
    orphan_path: String,
) -> Result<SwarmWorkspaceState, String> {
    let workspace = load_workspace(&app)?;
    let proposal = approved_swarm_proposal(&workspace, &workspace_configuration_id)?;
    let repo = swarm_repository(&workspace, &proposal)?;
    let root = swarm_worktree_root(&app)?;
    let records: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .cloned()
        .collect();
    let orphan = worktrees::scan_orphans(&repo, &root, &records)?
        .into_iter()
        .find(|entry| entry.path == orphan_path)
        .ok_or_else(|| "That path is not a discovered ProofSwarm orphan.".to_string())?;
    let branch = orphan
        .branch
        .filter(|branch| branch.starts_with("ps/"))
        .ok_or_else(|| "That orphan has no ProofSwarm branch to preserve.".to_string())?;
    let record = worktrees::WorktreeRecord {
        id: format!("wtr_{}_orphan", store::now_millis()),
        workspace_configuration_id: workspace_configuration_id.clone(),
        proposal_id: "orphan".to_string(),
        proposal_version: 0,
        task_id: "__orphan__".to_string(),
        path: orphan.path,
        branch,
        base_commit: proposal.request.id,
        head_commit: orphan.head_commit.unwrap_or_default(),
        state: worktrees::WorktreeState::Preserved,
        created_at: store::now_millis(),
    };
    with_workspace(&app, |workspace| {
        workspace.swarm_worktrees.push(record);
        Ok(())
    })?;
    swarm_workspace_state(app, workspace_configuration_id)
}

#[tauri::command]
fn delete_swarm_orphan(
    app: AppHandle,
    workspace_configuration_id: String,
    orphan_path: String,
    confirm_unmerged: bool,
) -> Result<SwarmWorkspaceState, String> {
    let workspace = load_workspace(&app)?;
    let proposal = approved_swarm_proposal(&workspace, &workspace_configuration_id)?;
    let repo = swarm_repository(&workspace, &proposal)?;
    let root = swarm_worktree_root(&app)?;
    let records: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .cloned()
        .collect();
    let orphan = worktrees::scan_orphans(&repo, &root, &records)?
        .into_iter()
        .find(|entry| entry.path == orphan_path)
        .ok_or_else(|| "That path is not a discovered ProofSwarm orphan.".to_string())?;
    let mut record = worktrees::WorktreeRecord {
        id: format!("wtr_{}_orphan", store::now_millis()),
        workspace_configuration_id: workspace_configuration_id.clone(),
        proposal_id: "orphan".to_string(),
        proposal_version: 0,
        task_id: "__orphan__".to_string(),
        path: orphan.path,
        branch: orphan.branch.unwrap_or_default(),
        base_commit: proposal.request.id,
        head_commit: orphan.head_commit.unwrap_or_default(),
        state: worktrees::WorktreeState::Active,
        created_at: store::now_millis(),
    };
    worktrees::cleanup(&repo, &root, &mut record, confirm_unmerged)?;
    with_workspace(&app, |workspace| {
        workspace.swarm_worktrees.push(record);
        Ok(())
    })?;
    swarm_workspace_state(app, workspace_configuration_id)
}

const DASHBOARD_MESSAGE_PREVIEW: usize = 4 * 1024;
const DASHBOARD_MESSAGE_LIMIT: usize = 150;
const MESSAGE_HISTORY_PAGE_LIMIT: usize = 150;

/// The one subject a capture-overflow notice is filed under, so a later poll
/// can recognise its own previous warning without matching on prose.
const TRUNCATION_NOTICE_SUBJECT: &str = "Terminal output truncated";
/// How long one such notice stands for. A flooding pane loses output on every
/// poll, and a notice every 1.5 seconds is a feed of nothing but notices.
const TRUNCATION_NOTICE_COOLDOWN_MS: u64 = 30_000;

/// How long a message waits for its recipient's pane to go quiet before it is
/// typed in anyway. See the delivery loop for why waiting forever is what a
/// strict quiet requirement amounts to.
const DELIVERY_PATIENCE_MS: u64 = 6_000;
/// How long any other repeated service notice stands for. Long enough that a
/// per-poll condition produces one line rather than forty a minute, short
/// enough that a condition which is still happening is still being reported.
const REPEATED_NOTICE_COOLDOWN_MS: u64 = 60_000;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DashboardMessage {
    #[serde(flatten)]
    message: swarm::AgentMessage,
    content_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmMessageCursor {
    created_at: u64,
    id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmMessageHistoryMetadata {
    total_count: usize,
    older_count: usize,
    has_older: bool,
    next_before: Option<SwarmMessageCursor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmMessageRoute {
    from_agent_id: String,
    to_agent_id: String,
    last_created_at: u64,
}

fn sorted_swarm_messages<'a>(
    stored: &'a [swarm::AgentMessage],
    swarm_id: &str,
) -> Vec<&'a swarm::AgentMessage> {
    let mut messages: Vec<_> = stored
        .iter()
        .filter(|message| message.swarm_id == swarm_id)
        .collect();
    messages.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    messages
}

fn swarm_message_tail(
    stored: &[swarm::AgentMessage],
    swarm_id: &str,
) -> (Vec<DashboardMessage>, SwarmMessageHistoryMetadata) {
    let messages = sorted_swarm_messages(stored, swarm_id);
    let total_count = messages.len();
    let start = total_count.saturating_sub(DASHBOARD_MESSAGE_LIMIT);
    let older_count = start;
    let tail = messages[start..]
        .iter()
        .map(|message| dashboard_message(message))
        .collect();
    let next_before = (older_count > 0).then(|| SwarmMessageCursor {
        created_at: messages[start].created_at,
        id: messages[start].id.clone(),
    });
    (
        tail,
        SwarmMessageHistoryMetadata {
            total_count,
            older_count,
            has_older: older_count > 0,
            next_before,
        },
    )
}

fn swarm_message_activity(
    messages: &[&swarm::AgentMessage],
    known_agent_ids: &std::collections::BTreeSet<String>,
) -> (
    Vec<SwarmMessageRoute>,
    std::collections::BTreeMap<String, usize>,
) {
    let mut sent_by_agent = std::collections::BTreeMap::new();
    let mut routes: std::collections::BTreeMap<(String, String), (u64, String, String, String)> =
        std::collections::BTreeMap::new();
    for message in messages {
        let Some(from) = message
            .sender_agent_id
            .as_ref()
            .filter(|sender| known_agent_ids.contains(*sender))
        else {
            continue;
        };
        *sent_by_agent.entry(from.clone()).or_insert(0) += 1;
        for to in message
            .recipient_agent_ids
            .iter()
            .filter(|recipient| *recipient != from && known_agent_ids.contains(*recipient))
        {
            let pair = if from < to {
                (from.clone(), to.clone())
            } else {
                (to.clone(), from.clone())
            };
            let order = (message.created_at, message.id.as_str());
            let replace = routes
                .get(&pair)
                .is_none_or(|stored| order > (stored.0, stored.1.as_str()));
            if replace {
                routes.insert(
                    pair,
                    (
                        message.created_at,
                        message.id.clone(),
                        from.clone(),
                        to.clone(),
                    ),
                );
            }
        }
    }
    let routes = routes
        .into_values()
        .map(
            |(last_created_at, _, from_agent_id, to_agent_id)| SwarmMessageRoute {
                from_agent_id,
                to_agent_id,
                last_created_at,
            },
        )
        .collect();
    (routes, sent_by_agent)
}

fn dashboard_message(message: &swarm::AgentMessage) -> DashboardMessage {
    let mut message = message.clone();
    let content_truncated = message.content.chars().count() > DASHBOARD_MESSAGE_PREVIEW;
    if content_truncated {
        message.content = message
            .content
            .chars()
            .take(DASHBOARD_MESSAGE_PREVIEW)
            .collect();
    }
    DashboardMessage {
        message,
        content_truncated,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SwarmDashboard {
    run: Option<swarm::SwarmRunRecord>,
    proposal: Option<manager::SwarmProposalRecord>,
    tasks: Vec<swarm::SwarmTaskRecord>,
    agents: Vec<swarm::SwarmAgentRecord>,
    messages: Vec<DashboardMessage>,
    /// Total persisted messages for this run. `messages` is only the bounded
    /// live tail; older records are fetched explicitly when the operator asks.
    message_count: usize,
    message_history: SwarmMessageHistoryMetadata,
    /// Lifetime summaries stay bounded by roster size, so tailing raw messages
    /// does not erase old graph routes or make per-agent totals dishonest.
    message_routes: Vec<SwarmMessageRoute>,
    sent_by_agent: std::collections::BTreeMap<String, usize>,
    completion_reports: Vec<swarm::SwarmCompletionReport>,
    verification_criteria: Vec<swarm::SwarmVerificationCriterion>,
    merge: Option<swarm::SwarmMergeRecord>,
    proof_package: Option<swarm::ProofPackageRecord>,
    worktrees: Vec<worktrees::WorktreeRecord>,
    sessions: Vec<session::RuntimeSessionRecord>,
}

fn current_swarm_run(
    workspace: &records::Workspace,
    workspace_configuration_id: &str,
) -> Option<swarm::SwarmRunRecord> {
    workspace
        .swarm_runs
        .iter()
        .filter(|run| run.workspace_configuration_id == workspace_configuration_id)
        .max_by_key(|run| run.created_at)
        .cloned()
}

fn swarm_dashboard_snapshot(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<SwarmDashboard, String> {
    swarm_dashboard_from(app, &load_workspace(app)?, workspace_configuration_id)
}

/// The same dashboard, built from a workspace the caller already holds.
///
/// The advance pass loads, mutates and saves the workspace and then used to ask
/// for a snapshot, which read the whole file back off disk and parsed it again —
/// once per poll, several times a second, over a file that grows all run.
fn swarm_dashboard_from(
    app: &AppHandle,
    workspace: &records::Workspace,
    workspace_configuration_id: &str,
) -> Result<SwarmDashboard, String> {
    let run = current_swarm_run(workspace, workspace_configuration_id);
    let proposal = workspace
        .swarm_proposals
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .max_by_key(|entry| entry.version)
        .cloned();
    let run_id = run.as_ref().map(|run| run.id.as_str());
    let belongs = |swarm_id: &str| run_id == Some(swarm_id);
    let (messages, message_history) = run_id
        .map(|run_id| swarm_message_tail(&workspace.swarm_messages, run_id))
        .unwrap_or_else(|| {
            (
                Vec::new(),
                SwarmMessageHistoryMetadata {
                    total_count: 0,
                    older_count: 0,
                    has_older: false,
                    next_before: None,
                },
            )
        });
    let known_agent_ids: std::collections::BTreeSet<_> = workspace
        .swarm_agents
        .iter()
        .filter(|agent| belongs(&agent.swarm_id))
        .map(|agent| agent.id.clone())
        .collect();
    let all_messages = run_id
        .map(|run_id| sorted_swarm_messages(&workspace.swarm_messages, run_id))
        .unwrap_or_default();
    let (message_routes, sent_by_agent) = swarm_message_activity(&all_messages, &known_agent_ids);
    let message_count = message_history.total_count;
    swarm::trace_transport(
        run_id.unwrap_or("no-run"),
        "dashboard-built",
        "",
        &format!("tail={}; total={}", messages.len(), message_count),
    );
    Ok(SwarmDashboard {
        tasks: workspace
            .swarm_tasks
            .iter()
            .filter(|entry| belongs(&entry.swarm_id))
            .cloned()
            .collect(),
        agents: workspace
            .swarm_agents
            .iter()
            .filter(|entry| belongs(&entry.swarm_id))
            .cloned()
            .collect(),
        messages,
        message_count,
        message_history,
        message_routes,
        sent_by_agent,
        completion_reports: workspace
            .swarm_completion_reports
            .iter()
            .filter(|entry| belongs(&entry.swarm_id))
            .cloned()
            .collect(),
        verification_criteria: workspace
            .swarm_verification_criteria
            .iter()
            .filter(|entry| belongs(&entry.swarm_id))
            .cloned()
            .collect(),
        merge: workspace
            .swarm_merges
            .iter()
            .filter(|entry| belongs(&entry.swarm_id))
            .max_by_key(|entry| entry.created_at)
            .cloned(),
        proof_package: workspace
            .swarm_proof_packages
            .iter()
            .filter(|entry| belongs(&entry.swarm_id))
            .max_by_key(|entry| entry.created_at)
            .cloned(),
        worktrees: workspace
            .swarm_worktrees
            .iter()
            .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
            .cloned()
            .collect(),
        sessions: session_manager(app).sessions_in_workspace(workspace_configuration_id),
        run,
        proposal,
    })
}

fn role_for_session(role: manager::ManagerRole) -> records::AgentRole {
    match role {
        // A Coordinator and a Scout both write no files, so they belong with
        // the planning roles rather than defaulting into Builder below.
        manager::ManagerRole::Planner
        | manager::ManagerRole::Researcher
        | manager::ManagerRole::Coordinator
        | manager::ManagerRole::Scout => records::AgentRole::Planner,
        manager::ManagerRole::Tester => records::AgentRole::Tester,
        manager::ManagerRole::Reviewer | manager::ManagerRole::SecurityReviewer => {
            records::AgentRole::Reviewer
        }
        _ => records::AgentRole::Builder,
    }
}

fn swarm_token(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .take(14)
        .collect::<String>()
        .to_ascii_lowercase()
}

fn run_scoped_id(prefix: &str, run_id: &str, index: usize) -> String {
    format!("{prefix}_{run_id}_{index}")
}

fn ensure_swarm_capacity(app: &AppHandle, needed: usize) -> Result<(), String> {
    let live = session_manager(app).live_count();
    let maximum = session::machine_session_capacity() as usize;
    let room = maximum.saturating_sub(live);
    if room < needed {
        return Err(format!(
            "This computer supports at most {maximum} terminals at once, and {live} are already open. This swarm needs {needed}, and there is room for {room}. Close another workspace's sessions first.",
        ));
    }
    Ok(())
}

fn set_swarm_terminals(
    configuration: &mut workspaces::WorkspaceConfiguration,
    terminals: Vec<workspaces::TerminalConfiguration>,
    now: u64,
) {
    configuration.terminals = terminals;
    let count = configuration.terminals.len() as u32;
    configuration.layout.terminal_count = count;
    configuration.layout.columns = match count {
        0 => 0,
        1 => 1,
        2..=6 => 2,
        _ => 4,
    };
    configuration.layout.rows = if count == 0 {
        0
    } else {
        count.div_ceil(configuration.layout.columns).max(1)
    };
    configuration.layout.pane_sizes = vec![1.0 / count.max(1) as f64; count as usize];
    configuration.concurrency.maximum_concurrent_sessions = session::machine_session_capacity();
    configuration.updated_at = now;
    configuration.last_opened_at = now;
}

/// Stops the panes a failed launch had already started, and says which of them
/// actually ended.
///
/// The return value is not decorative: `stop_sessions` confirms only the ids
/// that reached a terminal record. Discarding it let the rollback delete a
/// still-running agent's board directory and report that every pane had been
/// stopped.
fn stop_started_sessions(app: &AppHandle, session_ids: &[String]) -> bool {
    if session_ids.is_empty() {
        return true;
    }
    let stopped = session_manager(app).stop_sessions(session_ids, &session_events(app));
    session_manager(app).forget_sessions(session_ids);
    session_ids.iter().all(|id| stopped.contains(id))
}

fn launch_swarm_blocking(
    app: &AppHandle,
    workspace_configuration_id: &str,
    proposal_id: &str,
    proposal_version: u32,
) -> Result<(), String> {
    let _lifecycle = SWARM_LIFECYCLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let workspace = load_workspace(app)?;
    let proposal = approved_swarm_proposal(&workspace, workspace_configuration_id)?;
    if proposal.id != proposal_id || proposal.version != proposal_version {
        return Err("That launch approval is stale.".to_string());
    }
    if current_swarm_run(&workspace, workspace_configuration_id).is_some_and(|run| {
        run.proposal_id == proposal_id
            && run.proposal_version == proposal_version
            && !matches!(run.status, swarm::SwarmRunStatus::Cancelled)
    }) {
        return Err("That exact ProofSwarm run already exists.".to_string());
    }
    let repo = swarm_repository(&workspace, &proposal)?;
    let primary_head = worktrees::head(&repo)?;
    let target_branch = worktrees::current_branch(&repo)?;
    let worktree_records: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| {
            entry.workspace_configuration_id == workspace_configuration_id
                && entry.proposal_id == proposal.id
                && entry.proposal_version == proposal.version
                && entry.state == worktrees::WorktreeState::Active
        })
        .cloned()
        .collect();
    let base = worktree_records
        .first()
        .map(|record| record.base_commit.clone())
        .unwrap_or_else(|| primary_head.clone());
    if worktree_records
        .iter()
        .any(|record| record.base_commit != base)
        || primary_head != base
    {
        return Err(
            "The target branch moved after workspace preparation. Re-approve and prepare from the new HEAD."
                .to_string(),
        );
    }
    for task in proposal
        .graph
        .tasks
        .iter()
        .filter(|task| worktrees::task_is_writable(task))
    {
        if !worktree_records
            .iter()
            .any(|record| record.task_id == task.id)
        {
            return Err(format!(
                "Prepare the isolated workspace for “{}” first.",
                task.title
            ));
        }
    }

    let (mut run, mut tasks) = swarm::initial_run(&proposal, target_branch, base);
    run.permission_mode = if agents::auto_permissions() {
        swarm::SwarmPermissionMode::Auto
    } else {
        swarm::SwarmPermissionMode::Ask
    };
    let now = store::now_millis();
    // A proposal run's panes are still named by task, but its agents get the
    // same handles a squad's do: the chat feed and the message bus address
    // every run the same way, so no surface has to special-case a gated run.
    let handles = swarm::assign_handles(
        &proposal
            .graph
            .tasks
            .iter()
            .map(|task| task.role)
            .collect::<Vec<_>>(),
    );
    let mut agents = Vec::new();
    let mut terminals = Vec::new();
    for (index, task) in proposal.graph.tasks.iter().enumerate() {
        let terminal_id = run_scoped_id("swt", &run.id, index);
        let agent_id = run_scoped_id("agt", &run.id, index);
        let worktree = worktree_records
            .iter()
            .find(|record| record.task_id == task.id);
        if let Some(runtime_task) = tasks.iter_mut().find(|entry| entry.id == task.id) {
            runtime_task.worktree_id = worktree.map(|record| record.id.clone());
        }
        terminals.push(workspaces::TerminalConfiguration {
            id: terminal_id.clone(),
            pane_id: run_scoped_id("pane", &run.id, index),
            position: index as u32,
            runtime_id: Some(task.routing.selected_runtime_id.clone()),
            role: Some(task.role.label().to_string()),
            display_name: format!(
                "{} · {} · {} · {} · {}",
                task.role.label(),
                task.routing.selected_runtime_id,
                task.model
                    .recommended_model_id
                    .as_deref()
                    .unwrap_or("default model"),
                worktree
                    .map(|record| record.branch.as_str())
                    .unwrap_or("read-only"),
                task.id
            ),
            auto_start: false,
            // A swarm pane runs where the run placed it, never in a chosen folder.
            working_dir: None,
            created_at: now,
        });
        agents.push(swarm::SwarmAgentRecord {
            id: agent_id,
            swarm_id: run.id.clone(),
            task_id: task.id.clone(),
            role: task.role,
            handle: handles[index].clone(),
            // A proposal run keeps its notes in its worktree, not on a board.
            board_dir: String::new(),
            runtime_id: task.routing.selected_runtime_id.clone(),
            model_id: task.model.recommended_model_id.clone(),
            terminal_configuration_id: terminal_id,
            runtime_session_id: None,
            worktree_id: worktree.map(|record| record.id.clone()),
            branch: worktree.map(|record| record.branch.clone()),
            prompt_version: task.prompt_version,
            prompt_hash: swarm::stable_hash(&[
                &task.generated_prompt,
                &task.prompt_version.to_string(),
            ]),
            prompt_dispatched_at: None,
            status: swarm::SwarmAgentStatus::Queued,
            blocked_since: None,
            accumulated_blocked_ms: 0,
            last_activity_at: now,
            output_cursor: 0,
            pinned: false,
        });
    }
    run.status = swarm::SwarmRunStatus::Launching;
    let project = workspace
        .projects
        .iter()
        .find(|entry| entry.id == proposal.request.project_id)
        .cloned()
        .ok_or_else(|| "That project is no longer in FlagForge AI.".to_string())?;
    ensure_swarm_capacity(app, agents.len())?;
    let mut started_session_ids = Vec::with_capacity(agents.len());
    for agent in &mut agents {
        let task = swarm::task_for(&proposal, &agent.task_id)?;
        let cwd = agent
            .worktree_id
            .as_deref()
            .and_then(|id| worktree_records.iter().find(|record| record.id == id))
            .map(|record| record.path.clone())
            .unwrap_or_else(|| project.canonical_path.clone());
        let flags = models::launch_flags(
            &agent.runtime_id,
            agent.model_id.as_deref(),
            task.model.selected_reasoning_level,
        );
        let plan = session::plan_launch(
            &project.id,
            Some(&cwd),
            &agent.runtime_id,
            &runtime::detect_one,
            &|path| validate_project_path(path),
            &flags.args,
            // A swarm runs where its run says: the worktree or the project.
            None,
        );
        let outcome = plan.and_then(|plan| {
            session_manager(app).start_session(
                &plan,
                session::SessionRequest {
                    task_id: Some(task.id.clone()),
                    agent_role: role_for_session(task.role),
                    workspace_configuration_id: Some(workspace_configuration_id.to_string()),
                    terminal_configuration_id: Some(agent.terminal_configuration_id.clone()),
                    columns: 100,
                    rows: 30,
                    maximum_concurrent: session::machine_session_capacity(),
                    capture_output: true,
                    accepts_input: true,
                    ..Default::default()
                },
                session_events(app),
            )
        });
        match outcome {
            Ok(session) => {
                agent.runtime_session_id = Some(session.id.clone());
                agent.status = swarm::SwarmAgentStatus::Launching;
                agent.last_activity_at = store::now_millis();
                started_session_ids.push(session.id);
            }
            Err(reason) => {
                stop_started_sessions(app, &started_session_ids);
                return Err(format!(
                    "The swarm was not launched because {} could not start: {reason}. Every pane that had started was stopped and no run was saved.",
                    agent.handle
                ));
            }
        }
    }
    run.status = swarm::SwarmRunStatus::Running;
    run.updated_at = store::now_millis();
    let persist = with_workspace(app, |workspace| {
        if current_swarm_run(workspace, workspace_configuration_id).is_some_and(|existing| {
            existing.proposal_id == proposal.id
                && existing.proposal_version == proposal.version
                && !matches!(existing.status, swarm::SwarmRunStatus::Cancelled)
        }) {
            return Err("That exact ProofSwarm run already exists.".to_string());
        }
        let configuration = workspace
            .workspace_configurations
            .iter_mut()
            .find(|entry| entry.id == workspace_configuration_id)
            .ok_or_else(|| "That ProofSwarm workspace is no longer saved.".to_string())?;
        if configuration.product_mode != workspaces::ProductMode::ProofSwarm {
            return Err("That workspace belongs to ProofSpace.".to_string());
        }
        set_swarm_terminals(configuration, terminals, now);
        workspace.swarm_runs.push(run);
        workspace.swarm_tasks.extend(tasks);
        workspace.swarm_agents.extend(agents);
        Ok(())
    });
    if let Err(error) = persist {
        stop_started_sessions(app, &started_session_ids);
        return Err(format!(
            "The swarm started no durable run: {error} Every pane was stopped."
        ));
    }
    Ok(())
}

#[tauri::command]
async fn launch_swarm(
    app: AppHandle,
    workspace_configuration_id: String,
    proposal_id: String,
    proposal_version: u32,
) -> Result<SwarmDashboard, String> {
    let launch_app = app.clone();
    let launch_workspace = workspace_configuration_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        launch_swarm_blocking(
            &launch_app,
            &launch_workspace,
            &proposal_id,
            proposal_version,
        )
    })
    .await
    .map_err(|error| format!("The swarm could not be launched: {error}"))??;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

/* --- direct squad --- */

/// One member of the shipped Squad preset, exactly as the wizard sends it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SquadMemberSpec {
    role: String,
    runtime_id: String,
    #[serde(default)]
    model_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SquadLaunchSpec {
    name: String,
    cwd: String,
    mission: String,
    #[serde(default)]
    permission_mode: swarm::SwarmPermissionMode,
    #[serde(default)]
    context_items: Vec<swarm::SwarmContextItem>,
    members: Vec<SquadMemberSpec>,
}

/// The roles a squad may be made of: this role name, this FlagForge AI role.
///
/// Only the names are Rust's — the renderer cannot invent a role. The *counts*
/// are the wizard's, because the presets are 5, 10 and 15 and pinning one
/// roster here refused the two larger ones at launch.
const SQUAD_ROLES: [(&str, manager::ManagerRole); 4] = [
    ("coordinator", manager::ManagerRole::Coordinator),
    ("builder", manager::ManagerRole::GeneralBuilder),
    ("scout", manager::ManagerRole::Scout),
    ("reviewer", manager::ManagerRole::Reviewer),
];

/// The longest supporting-context list, and the longest entry in it. Both end
/// up inside a preamble typed into five PTYs, so neither is unbounded.
const MAX_CONTEXT_ITEMS: usize = 40;
const MAX_CONTEXT_VALUE_CHARS: usize = 400;
const MAX_SQUAD_NAME_CHARS: usize = 72;
const MAX_SQUAD_MISSION_CHARS: usize = 4_000;

fn validate_squad_limits(name: &str, mission: &str, context_count: usize) -> Result<(), String> {
    if mission.trim().chars().count() > MAX_SQUAD_MISSION_CHARS {
        return Err(format!(
            "A squad mission may be at most {MAX_SQUAD_MISSION_CHARS} characters."
        ));
    }
    if name.trim().chars().count() > MAX_SQUAD_NAME_CHARS {
        return Err(format!(
            "A squad name may be at most {MAX_SQUAD_NAME_CHARS} characters."
        ));
    }
    if context_count > MAX_CONTEXT_ITEMS {
        return Err(format!(
            "A squad may include at most {MAX_CONTEXT_ITEMS} context items."
        ));
    }
    Ok(())
}

fn squad_model_catalog(runtime_id: &str) -> Result<Vec<String>, String> {
    if runtime_id == agents::AGENT_OPENCODE {
        return opencode::list_opencode_models_blocking()
            .map(|models| models.into_iter().map(|model| model.id).collect());
    }
    if matches!(
        runtime_id,
        agents::AGENT_CLAUDE_CODE | agents::AGENT_CODEX_CLI | agents::AGENT_GROK_BUILD
    ) {
        return agent_models::list_agent_models_blocking(runtime_id)
            .map(|models| models.into_iter().map(|model| model.id).collect());
    }
    Err("This CLI does not have a supported swarm model catalog.".to_string())
}

fn safe_squad_model_id(runtime_id: &str, model_id: &str) -> bool {
    if runtime_id == agents::AGENT_OPENCODE {
        return opencode::is_model_id(model_id);
    }
    !model_id.is_empty()
        && !model_id.starts_with('-')
        && model_id.len() <= 200
        && model_id.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-')
        })
}

/// Confirms selected model IDs against each installed provider's current list
/// before the launch creates any squad files or terminals.
fn validate_squad_model_selections(members: &[SquadMemberSpec]) -> Result<(), String> {
    let mut catalogs = HashMap::<String, Vec<String>>::new();
    for member in members {
        let Some(model_id) = member.model_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        if !safe_squad_model_id(&member.runtime_id, model_id) {
            return Err("A selected swarm model id is invalid.".to_string());
        }
        if !catalogs.contains_key(&member.runtime_id) {
            let catalog = squad_model_catalog(&member.runtime_id).map_err(|_| {
                format!(
                    "FlagForge AI could not verify the selected model for {}. Refresh its model list and try again.",
                    member.runtime_id
                )
            })?;
            catalogs.insert(member.runtime_id.clone(), catalog);
        }
        if !catalogs
            .get(&member.runtime_id)
            .is_some_and(|catalog| catalog.iter().any(|available| available == model_id))
        {
            return Err(format!(
                "The selected model is no longer available for {}. Choose a current model and try again.",
                member.runtime_id
            ));
        }
    }
    Ok(())
}

fn squad_model_args(runtime_id: &str, model_id: Option<&str>) -> Result<Vec<String>, String> {
    let Some(model_id) = model_id.filter(|id| !id.is_empty()) else {
        return Ok(Vec::new());
    };
    if !safe_squad_model_id(runtime_id, model_id)
        || !matches!(
            runtime_id,
            agents::AGENT_CLAUDE_CODE
                | agents::AGENT_CODEX_CLI
                | agents::AGENT_GROK_BUILD
                | agents::AGENT_OPENCODE
        )
    {
        return Err("That model cannot be passed to this swarm CLI.".to_string());
    }
    Ok(vec!["--model".to_string(), model_id.to_string()])
}

/// Checks the members are a launchable roster and returns their roles in the
/// order they were sent, which is the order handles are assigned in.
///
/// The rule is the shape every preset shares rather than one preset's counts:
/// one coordinator however big it gets, because two agents splitting the same
/// mission is two plans, and at least one builder, because building is the
/// work. Every agent is one PTY, so the roster cannot exceed `MAX_TERMINALS`.
fn squad_roles(members: &[SquadMemberSpec]) -> Result<Vec<manager::ManagerRole>, String> {
    let mut roles = Vec::with_capacity(members.len());
    for member in members {
        let wanted = member.role.trim().to_ascii_lowercase();
        let Some((_, role)) = SQUAD_ROLES.iter().find(|(name, _)| *name == wanted) else {
            return Err(format!("`{}` is not a squad role.", member.role));
        };
        roles.push(*role);
    }
    if roles.len() > workspaces::max_terminals() as usize {
        return Err(format!(
            "A squad of {} needs {} terminals, and FlagForge AI runs at most {} at once.",
            roles.len(),
            roles.len(),
            workspaces::max_terminals(),
        ));
    }
    let count = |wanted: manager::ManagerRole| roles.iter().filter(|role| **role == wanted).count();
    let coordinators = count(manager::ManagerRole::Coordinator);
    if coordinators != 1 {
        return Err(format!(
            "A squad needs exactly one coordinator; this one has {coordinators}."
        ));
    }
    if count(manager::ManagerRole::GeneralBuilder) == 0 {
        return Err("A squad needs at least one builder.".to_string());
    }
    Ok(roles)
}

/// A single path component that cannot be anything but a name.
///
/// Slugs and handles are already ASCII alphanumerics and hyphens by
/// construction, so this never fires in practice — it is here because it is the
/// check that would have to hold if either rule were ever loosened.
fn safe_board_component(value: &str) -> Result<&str, String> {
    let plain = !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-');
    if !plain || value.starts_with('-') {
        return Err("That swarm name cannot be used as a folder name.".to_string());
    }
    Ok(value)
}

/// Creates the boards root and one board directory per agent, under the chosen
/// working directory, before anything is spawned.
///
/// The containment check is made against the canonical result rather than the
/// path that was joined: a `.proofstack` that is a symlink pointing out of the
/// checkout would otherwise put five agents' boards somewhere the operator
/// never chose, and every board path is handed to an agent as a place to write.
///
/// One component at a time, checking each before joining the next, so a link
/// part-way down is caught before anything is built on the far side of it —
/// creating the whole chain first and checking afterwards refused the launch
/// but still left folders in whatever directory the link pointed at.
fn create_squad_boards(
    cwd: &Path,
    slug: &str,
    handles: &[String],
) -> Result<(String, Vec<String>), String> {
    let canonical_cwd = fs::canonicalize(cwd)
        .map_err(|_| "That folder no longer exists or cannot be reached.".to_string())?;
    let contained = |path: &Path| -> Result<PathBuf, String> {
        let resolved = fs::canonicalize(path)
            .map_err(|_| "The board folder could not be read back.".to_string())?;
        if !resolved.starts_with(&canonical_cwd) {
            return Err("The board folder would sit outside the chosen directory.".to_string());
        }
        Ok(resolved)
    };
    let mut boards_root = canonical_cwd.clone();
    for component in [
        ".proofstack",
        "swarm",
        safe_board_component(slug)?,
        "boards",
    ] {
        boards_root = boards_root.join(component);
        fs::create_dir_all(&boards_root)
            .map_err(|_| "FlagForge AI could not create the boards folder.".to_string())?;
        boards_root = contained(&boards_root)?;
    }
    let mut board_dirs = Vec::with_capacity(handles.len());
    for handle in handles {
        let board = boards_root.join(safe_board_component(handle)?);
        // The outbox is made here rather than left to the agent, so the first
        // message of the run is a file write into a directory that exists
        // instead of a directory that has to be created first.
        fs::create_dir_all(board.join(swarm::OUTBOX_DIR))
            .map_err(|_| format!("FlagForge AI could not create {handle}'s board folder."))?;
        board_dirs.push(contained(&board)?.to_string_lossy().into_owned());
    }
    Ok((boards_root.to_string_lossy().into_owned(), board_dirs))
}

/// Resolves exactly one run directory under a project's managed swarm folder.
/// Stored paths are never trusted as deletion targets until canonical
/// containment and the final `boards` component have both been rechecked.
fn squad_boards_run_root(cwd: &Path, boards_root: &Path) -> Result<Option<PathBuf>, String> {
    if !boards_root.exists() {
        return Ok(None);
    }
    let cwd = fs::canonicalize(cwd)
        .map_err(|_| "The squad project folder can no longer be reached.".to_string())?;
    let managed = cwd.join(".proofstack").join("swarm");
    let managed = fs::canonicalize(&managed)
        .map_err(|_| "The managed squad folder can no longer be reached.".to_string())?;
    let boards = fs::canonicalize(boards_root)
        .map_err(|_| "The squad board folder can no longer be reached.".to_string())?;
    let run_root = boards
        .parent()
        .ok_or_else(|| "The squad board folder has no run directory.".to_string())?;
    let boards_metadata = fs::symlink_metadata(boards_root)
        .map_err(|error| format!("The squad board folder could not be inspected: {error}"))?;
    let run_metadata = fs::symlink_metadata(run_root)
        .map_err(|error| format!("The squad run folder could not be inspected: {error}"))?;
    if boards.file_name().and_then(|value| value.to_str()) != Some("boards")
        || run_root.parent() != Some(managed.as_path())
        || !boards_metadata.is_dir()
        || boards_metadata.file_type().is_symlink()
        || !run_metadata.is_dir()
        || run_metadata.file_type().is_symlink()
    {
        return Err(
            "The stored squad board path is outside this project's managed swarm folder. Nothing was deleted."
                .to_string(),
        );
    }
    Ok(Some(run_root.to_path_buf()))
}

fn remove_squad_boards(cwd: &Path, boards_root: &Path) -> Result<(), String> {
    let Some(run_root) = squad_boards_run_root(cwd, boards_root)? else {
        return Ok(());
    };
    fs::remove_dir_all(&run_root)
        .map_err(|error| format!("The squad board folder could not be removed: {error}"))
}

/// Starts a squad: one agent per roster slot, one PTY each, one directory, no
/// proposal.
///
/// Every check happens before the first directory is created and the first
/// record is stored, so a launch that cannot succeed leaves nothing behind —
/// there is no half-started squad to clean up and no orphaned PTY.
fn launch_squad_blocking(
    app: &AppHandle,
    workspace_configuration_id: &str,
    spec: SquadLaunchSpec,
) -> Result<(), String> {
    let _lifecycle = SWARM_LIFECYCLE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let workspace = load_workspace(app)?;
    let configuration = workspace
        .workspace_configurations
        .iter()
        .find(|entry| entry.id == workspace_configuration_id)
        .ok_or_else(|| "That ProofSwarm workspace is no longer saved.".to_string())?;
    if configuration.product_mode != workspaces::ProductMode::ProofSwarm {
        return Err("That workspace belongs to ProofSpace.".to_string());
    }
    if current_swarm_run(&workspace, workspace_configuration_id).is_some_and(|run| {
        !matches!(
            run.status,
            swarm::SwarmRunStatus::Closed | swarm::SwarmRunStatus::Cancelled
        )
    }) {
        return Err(
            "This workspace already has a swarm. Close it before starting another.".to_string(),
        );
    }

    // A ProofSwarm workspace belongs to exactly one project, and its squad runs
    // inside that project's folder. Choosing the project by matching the picked
    // folder against every open project instead let a nested or sibling
    // checkout win: the five panes ran in one project while the saved
    // workspace, the sidebar and the editor all still named another.
    let project = workspace
        .projects
        .iter()
        .find(|entry| entry.id == configuration.project_id)
        .cloned()
        .ok_or_else(|| "That ProofSwarm's project is no longer in FlagForge AI.".to_string())?;
    let root = fs::canonicalize(&project.canonical_path)
        .map_err(|_| format!("{}'s folder can no longer be read.", project.name))?;
    // The renderer sends a folder; only one that resolves inside this
    // ProofSwarm's own project is ever spawned in, so a squad cannot be
    // pointed at somewhere FlagForge AI was never given.
    let cwd = validate_project_path(&spec.cwd)?;
    if !cwd.starts_with(&root) {
        return Err(format!(
            "A squad in this ProofSwarm runs inside {}. Choose that folder or one inside it, or open ProofSwarm on the other project.",
            project.name
        ));
    }

    validate_squad_limits(&spec.name, &spec.mission, spec.context_items.len())?;
    let mission_text = spec.mission.trim();
    let mission = task::validate_prompt(mission_text, true)?;
    let roles = squad_roles(&spec.members)?;
    ensure_swarm_capacity(app, spec.members.len())?;
    for member in &spec.members {
        let detection = runtime::detect_one(&member.runtime_id)
            .ok_or_else(|| format!("`{}` is not a supported runtime.", member.runtime_id))?;
        // The same stance `session::plan_launch` takes for a ProofSpace pane:
        // `Unverified` launches. It means the executable is there and runnable
        // but FlagForge AI could not confirm a sign-in state — usually because
        // the CLI documents no status command. Refusing it would make every
        // such agent unlaunchable in a squad over a question its own first
        // screen answers.
        if !matches!(
            detection.readiness,
            runtime::RuntimeReadiness::Ready | runtime::RuntimeReadiness::Unverified
        ) {
            return Err(format!(
                "{} is not ready to launch. Check it in Settings.",
                detection.display_name
            ));
        }
        if spec.permission_mode == swarm::SwarmPermissionMode::Auto
            && !agents::agents_with_explicit_auto_mode().contains(&member.runtime_id.as_str())
        {
            return Err(format!(
                "{} does not provide a documented Auto mode. Choose Ask before actions or select a CLI with an Auto mode.",
                detection.display_name
            ));
        }
    }
    validate_squad_model_selections(&spec.members)?;
    let context_items: Vec<swarm::SwarmContextItem> = spec
        .context_items
        .iter()
        .filter(|item| matches!(item.kind.as_str(), "path" | "url"))
        .take(MAX_CONTEXT_ITEMS)
        .map(|item| swarm::SwarmContextItem {
            kind: item.kind.clone(),
            value: item
                .value
                .trim()
                .chars()
                .take(MAX_CONTEXT_VALUE_CHARS)
                .collect(),
        })
        .filter(|item| !item.value.is_empty())
        .collect();

    let now = store::now_millis();
    let run_id = store::unique_id("swr");
    let name = spec.name.trim().to_string();
    let name = if name.is_empty() {
        mission.chars().take(72).collect()
    } else {
        name
    };
    let handles = swarm::assign_handles(&roles);
    let (boards_root, board_dirs) =
        create_squad_boards(&cwd, &swarm::board_slug(&name, &run_id), &handles)?;

    let cwd_text = cwd.to_string_lossy().into_owned();
    let mut run = swarm::SwarmRunRecord {
        id: run_id.clone(),
        workspace_configuration_id: workspace_configuration_id.to_string(),
        project_id: project.id.clone(),
        // Empty on purpose: the operator approved this run by launching it, so
        // there is no proposal version for anything to be stale against.
        proposal_id: String::new(),
        proposal_version: 0,
        manager_request_id: String::new(),
        original_request: mission.clone(),
        name,
        status: swarm::SwarmRunStatus::Launching,
        permission_mode: spec.permission_mode,
        // A squad shares one checkout and merges nothing, so a branch and a
        // base commit here would be a claim no later step ever checks.
        target_branch: String::new(),
        base_commit: String::new(),
        approved_prompt_versions: std::collections::BTreeMap::new(),
        cwd: cwd_text.clone(),
        boards_root: boards_root.clone(),
        mission: mission.clone(),
        context_items: context_items.clone(),
        created_at: now,
        updated_at: now,
        closed_at: None,
    };

    let mut agents = Vec::new();
    let mut terminals = Vec::new();
    for (index, member) in spec.members.iter().enumerate() {
        let terminal_id = run_scoped_id("swt", &run.id, index);
        terminals.push(workspaces::TerminalConfiguration {
            id: terminal_id.clone(),
            pane_id: run_scoped_id("pane", &run.id, index),
            position: index as u32,
            runtime_id: Some(member.runtime_id.clone()),
            role: Some(roles[index].label().to_string()),
            // The handle and nothing else: it is what the operator reads in the
            // chat feed and what the agents address each other by, so a pane
            // labelled anything else would be a second name for the same agent.
            display_name: handles[index].clone(),
            auto_start: false,
            // A squad pane runs in the squad's own directory.
            working_dir: None,
            created_at: now,
        });
        agents.push(swarm::SwarmAgentRecord {
            id: run_scoped_id("agt", &run.id, index),
            swarm_id: run.id.clone(),
            // A squad has no task graph: the coordinator produces the task list
            // at runtime, and it lives in messages rather than in records.
            task_id: String::new(),
            role: roles[index],
            handle: handles[index].clone(),
            board_dir: board_dirs[index].clone(),
            runtime_id: member.runtime_id.clone(),
            model_id: member.model_id.clone().filter(|id| !id.is_empty()),
            terminal_configuration_id: terminal_id,
            runtime_session_id: None,
            worktree_id: None,
            branch: None,
            prompt_version: preamble::PREAMBLE_VERSION,
            prompt_hash: String::new(),
            prompt_dispatched_at: None,
            status: swarm::SwarmAgentStatus::Queued,
            blocked_since: None,
            accumulated_blocked_ms: 0,
            last_activity_at: now,
            output_cursor: 0,
            pinned: false,
        });
    }
    // Rendered once the whole roster exists, because every preamble lists every
    // teammate. The hash records what the agent was actually briefed with.
    let briefings: Vec<String> = agents
        .iter()
        .map(|agent| squad_preamble(&run, &agents, agent))
        .collect();
    for (agent, briefing) in agents.iter_mut().zip(&briefings) {
        agent.prompt_hash = swarm::stable_hash(&[briefing]);
    }

    let mut started_session_ids = Vec::with_capacity(agents.len());
    for agent in &mut agents {
        match start_squad_session(
            app,
            workspace_configuration_id,
            &project.id,
            agent,
            &cwd_text,
            spec.permission_mode,
        ) {
            Ok(session_id) => {
                agent.runtime_session_id = Some(session_id.clone());
                agent.status = swarm::SwarmAgentStatus::Launching;
                agent.last_activity_at = store::now_millis();
                started_session_ids.push(session_id);
            }
            Err(reason) => {
                // The boards are only removed once every pane that had started
                // is confirmed gone. Deleting a still-running agent's board
                // directory out from under it, and then reporting that
                // everything was stopped, is worse than leaving a directory
                // behind for the operator to find.
                let all_stopped = stop_started_sessions(app, &started_session_ids);
                let cleanup = if all_stopped {
                    remove_squad_boards(Path::new(&cwd_text), Path::new(&boards_root))
                } else {
                    Ok(())
                };
                return Err(format!(
                    "The squad was not launched because {} could not start: {reason}.{}{}",
                    agent.handle,
                    if all_stopped {
                        " Every pane that had started was stopped and no run was saved."
                    } else {
                        " Some panes that had started could not be confirmed stopped, so their boards were kept. Check the terminals before launching again."
                    },
                    cleanup
                        .err()
                        .map(|error| format!(" Board cleanup also failed: {error}"))
                        .unwrap_or_default()
                ));
            }
        }
    }

    run.status = swarm::SwarmRunStatus::Running;
    run.updated_at = store::now_millis();
    let persist = with_workspace(app, |workspace| {
        if current_swarm_run(workspace, workspace_configuration_id).is_some_and(|existing| {
            !matches!(
                existing.status,
                swarm::SwarmRunStatus::Closed | swarm::SwarmRunStatus::Cancelled
            )
        }) {
            return Err("This workspace already has a live swarm.".to_string());
        }
        let configuration = workspace
            .workspace_configurations
            .iter_mut()
            .find(|entry| entry.id == workspace_configuration_id)
            .ok_or_else(|| "That ProofSwarm workspace is no longer saved.".to_string())?;
        if configuration.product_mode != workspaces::ProductMode::ProofSwarm {
            return Err("That workspace belongs to ProofSpace.".to_string());
        }
        set_swarm_terminals(configuration, terminals, now);
        workspace.swarm_runs.push(run);
        workspace.swarm_agents.extend(agents);
        Ok(())
    });
    if let Err(error) = persist {
        let all_stopped = stop_started_sessions(app, &started_session_ids);
        let cleanup = if all_stopped {
            remove_squad_boards(Path::new(&cwd_text), Path::new(&boards_root))
        } else {
            Ok(())
        };
        return Err(format!(
            "The squad started no durable run: {error}{}{}",
            if all_stopped {
                " Every pane was stopped."
            } else {
                " Some panes could not be confirmed stopped, so their boards were kept. Check the terminals before launching again."
            },
            cleanup
                .err()
                .map(|cause| format!(" Board cleanup also failed: {cause}"))
                .unwrap_or_default()
        ));
    }
    Ok(())
}

/// The one permission a squad cannot run without: writing its own boards.
///
/// The transport is a file. An agent that cannot write one cannot say anything
/// at all — and because the CLI asks about the *first* write in each pane, that
/// question lands on the coordinator's opening round of assignments. Nobody is
/// looking at the terminals at that moment; they are watching the chat, which
/// stays empty for the rest of the run while five panes hold a dialog. Every
/// agent-to-agent message in this product waits behind that one prompt.
///
/// So the run's own board tree is pre-allowed and nothing else is. A source
/// edit, a shell command, a write anywhere outside `boards/` still raises the
/// CLI's own prompt exactly as it ships. The file sits beside the boards rather
/// than inside them, so an agent cannot widen its own grant, and it is removed
/// with the run directory.
///
/// Returns no arguments rather than an error when it cannot be written: a squad
/// that launches and asks about its first message is worse than a squad that
/// does not launch, but only slightly, and refusing the launch outright would
/// take away the pane the operator answers it in.
fn board_permission_args(agent: &swarm::SwarmAgentRecord) -> Vec<String> {
    if agent.runtime_id != runtime::RUNTIME_CLAUDE_CODE || agent.board_dir.is_empty() {
        return Vec::new();
    }
    let Some(boards_root) = Path::new(&agent.board_dir).parent() else {
        return Vec::new();
    };
    let Some(run_root) = boards_root.parent() else {
        return Vec::new();
    };
    let tree = boards_root.to_string_lossy();
    // `Edit`, not `Write`. The CLI matches every file-editing tool against its
    // `Edit` rules and none against its `Write` rules — a `Write(...)` entry is
    // not a second safety net, it is an inert rule that prints a warning into
    // the pane on every launch. `//path` is the absolute form.
    let allow = [format!("Edit(//{}/**)", tree.trim_start_matches('/'))];
    let settings = serde_json::json!({ "permissions": { "allow": allow } });
    let path = run_root.join("board-permissions.json");
    if fs::write(&path, settings.to_string()).is_err() {
        return Vec::new();
    }
    vec![
        "--settings".to_string(),
        path.to_string_lossy().into_owned(),
    ]
}

/// Brings one squad agent's PTY up in the run's working directory.
///
/// Shared by launch and restart so a restarted agent comes back exactly as it
/// first came up: same terminal pane, same directory, same runtime.
fn start_squad_session(
    app: &AppHandle,
    workspace_configuration_id: &str,
    project_id: &str,
    agent: &swarm::SwarmAgentRecord,
    cwd: &str,
    permission_mode: swarm::SwarmPermissionMode,
) -> Result<String, String> {
    // Keep the provider's normal interactive CLI, adding only the explicitly
    // selected model and the board grant needed for swarm communication.
    let model_args = squad_model_args(&agent.runtime_id, agent.model_id.as_deref())?;
    let args: Vec<String> = model_args
        .into_iter()
        .chain(board_permission_args(agent))
        .collect();
    let plan = session::plan_swarm_launch_with_auto_mode(
        project_id,
        Some(cwd),
        &agent.runtime_id,
        &runtime::detect_one,
        &|path| validate_project_path(path),
        &args,
        // A squad runs in the run's own directory, not a pane's choice.
        None,
        permission_mode == swarm::SwarmPermissionMode::Auto,
    )?;
    let session = session_manager(app).start_session(
        &plan,
        session::SessionRequest {
            agent_role: role_for_session(agent.role),
            workspace_configuration_id: Some(workspace_configuration_id.to_string()),
            terminal_configuration_id: Some(agent.terminal_configuration_id.clone()),
            columns: 100,
            rows: 30,
            maximum_concurrent: session::machine_session_capacity(),
            capture_output: true,
            accepts_input: true,
            ..Default::default()
        },
        session_events(app),
    )?;
    Ok(session.id)
}

/// The briefing one squad agent gets, built from the stored records alone.
///
/// Called at launch to record its hash and again at dispatch to type it, and
/// the two agree because nothing outside these records feeds it.
fn squad_preamble(
    run: &swarm::SwarmRunRecord,
    roster: &[swarm::SwarmAgentRecord],
    agent: &swarm::SwarmAgentRecord,
) -> String {
    preamble::render(
        agent,
        &preamble::PreambleContext {
            mission: &run.mission,
            cwd: &run.cwd,
            boards_root: &run.boards_root,
            context_items: &run.context_items,
            roster,
        },
    )
}

#[tauri::command]
async fn launch_squad(
    app: AppHandle,
    workspace_configuration_id: String,
    spec: SquadLaunchSpec,
) -> Result<SwarmDashboard, String> {
    let launch_app = app.clone();
    let launch_workspace = workspace_configuration_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        launch_squad_blocking(&launch_app, &launch_workspace, spec)
    })
    .await
    .map_err(|error| format!("The squad could not be launched: {error}"))??;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

/// Brings one squad agent's pane back up, keeping its handle and its board.
///
/// The preamble is dispatched again by `advance_swarm`, because a restarted
/// CLI has no memory of the first one: `prompt_dispatched_at` is cleared so the
/// same idle-aware path that briefed it at launch briefs it again.
#[tauri::command]
async fn restart_squad_agent(
    app: AppHandle,
    workspace_configuration_id: String,
    agent_id: String,
) -> Result<SwarmDashboard, String> {
    let restart_app = app.clone();
    let restart_workspace = workspace_configuration_id.clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        // Restarting starts a PTY for a workspace, so it is serialised against
        // deletion and launch: a restart that raced a delete used to leave a
        // fresh process behind whose workspace had already been forgotten.
        let _lifecycle = SWARM_LIFECYCLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let workspace = load_workspace(&restart_app)?;
        let run = current_swarm_run(&workspace, &restart_workspace)
            .ok_or_else(|| "That swarm is not running.".to_string())?;
        if run.cwd.is_empty() {
            return Err("Only a squad agent can be restarted in place.".to_string());
        }
        let agent = workspace
            .swarm_agents
            .iter()
            .find(|entry| entry.id == agent_id && entry.swarm_id == run.id)
            .cloned()
            .ok_or_else(|| "That agent does not belong to this swarm.".to_string())?;
        // Whatever is left of the old pane goes first: two live PTYs bound to
        // one terminal configuration would both write into the same pane. The
        // usual reason to restart is that the process already died, so a stop
        // that finds nothing to stop is the expected case, not a failure — but
        // a stop that could not be *confirmed* is different. Starting the
        // replacement anyway leaves the old process running with nothing left
        // holding its handles, so the restart refuses instead.
        if let Some(session_id) = agent.runtime_session_id.as_deref() {
            session_manager(&restart_app)
                .stop_session(session_id, &session_events(&restart_app))
                .map_err(|_| {
                    "This agent's previous process has not ended yet, so FlagForge AI did not start a second one. Try again in a moment."
                        .to_string()
                })?;
        }
        let session_id = start_squad_session(
            &restart_app,
            &restart_workspace,
            &run.project_id,
            &agent,
            &run.cwd,
            run.permission_mode,
        )?;
        let persisted = with_workspace(&restart_app, |workspace| {
            let stored = workspace
                .swarm_agents
                .iter_mut()
                .find(|entry| entry.id == agent_id && entry.swarm_id == run.id)
                .ok_or_else(|| "That agent is no longer saved.".to_string())?;
            stored.runtime_session_id = Some(session_id.clone());
            swarm::set_agent_status(stored, swarm::SwarmAgentStatus::Launching, store::now_millis());
            // The new PTY's capture starts empty, so a cursor into the old
            // stream would skip past whatever the fresh one prints first.
            stored.output_cursor = 0;
            stored.prompt_dispatched_at = None;
            stored.last_activity_at = store::now_millis();
            // A run is Blocked because an agent wedged. Once the last wedged
            // pane has been replaced there is nothing left blocking it, and a
            // header still reading "blocked" over a working squad is a lie the
            // operator has no way to clear.
            let wedged = workspace.swarm_agents.iter().any(|entry| {
                entry.swarm_id == run.id && entry.status == swarm::SwarmAgentStatus::Wedged
            });
            if !wedged {
                if let Some(stored_run) = workspace.swarm_runs.iter_mut().find(|entry| {
                    entry.id == run.id && entry.status == swarm::SwarmRunStatus::Blocked
                }) {
                    stored_run.status = swarm::SwarmRunStatus::Running;
                    stored_run.updated_at = store::now_millis();
                }
            }
            Ok(())
        });
        // The process exists but nothing owns it: an unwritable workspace or an
        // agent that disappeared while the PTY was starting. Take it back down
        // rather than leave a squad member running that no view can ever show,
        // stop, or restart again.
        if persisted.is_err() {
            stop_started_sessions(&restart_app, &[session_id]);
        }
        persisted
    })
    .await
    .map_err(|error| format!("That agent could not be restarted: {error}"))??;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

/// Bounded fuzzy path search for the mission box's `@`-picker.
///
/// A project id rather than a path, like every other file command: the root is
/// looked up from the workspace and revalidated, so the renderer never names a
/// folder to be walked.
#[tauri::command]
fn search_project_paths(
    app: AppHandle,
    project_id: String,
    query: String,
    limit: usize,
) -> Result<Vec<String>, String> {
    let workspace = load_workspace(&app)?;
    let project = workspace
        .projects
        .iter()
        .find(|entry| entry.id == project_id)
        .ok_or_else(|| "That project is no longer in FlagForge AI.".to_string())?;
    let root = validate_project_path(&project.canonical_path)?;
    files::search_paths(&root, &query, limit.clamp(1, 200))
}

#[tauri::command]
fn swarm_dashboard(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn swarm_message_history(
    app: AppHandle,
    workspace_configuration_id: String,
    before_message_id: String,
    limit: usize,
) -> Result<Vec<DashboardMessage>, String> {
    let workspace = load_workspace(&app)?;
    let run = current_swarm_run(&workspace, &workspace_configuration_id)
        .ok_or_else(|| "No squad is running in this workspace.".to_string())?;
    swarm_message_history_page(
        &workspace.swarm_messages,
        &run.id,
        &before_message_id,
        limit,
    )
}

fn swarm_message_history_page(
    stored: &[swarm::AgentMessage],
    swarm_id: &str,
    before_message_id: &str,
    limit: usize,
) -> Result<Vec<DashboardMessage>, String> {
    let messages = sorted_swarm_messages(stored, swarm_id);
    let end = messages
        .iter()
        .position(|message| message.id == before_message_id)
        .ok_or_else(|| "That message is no longer in this run.".to_string())?;
    let start = end.saturating_sub(limit.clamp(1, MESSAGE_HISTORY_PAGE_LIMIT));
    Ok(messages[start..end]
        .iter()
        .map(|message| dashboard_message(message))
        .collect())
}

#[tauri::command]
fn swarm_message_content(
    app: AppHandle,
    workspace_configuration_id: String,
    message_id: String,
) -> Result<String, String> {
    let workspace = load_workspace(&app)?;
    let run = current_swarm_run(&workspace, &workspace_configuration_id)
        .ok_or_else(|| "No squad is running in this workspace.".to_string())?;
    swarm_message_full_content(&workspace.swarm_messages, &run.id, &message_id)
}

fn swarm_message_full_content(
    stored: &[swarm::AgentMessage],
    swarm_id: &str,
    message_id: &str,
) -> Result<String, String> {
    stored
        .iter()
        .find(|message| message.swarm_id == swarm_id && message.id == message_id)
        .map(|message| message.content.clone())
        .ok_or_else(|| "That message is no longer in this run.".to_string())
}

fn verification_status(status: verify::VerificationStatus) -> swarm::SwarmCriterionStatus {
    match status {
        verify::VerificationStatus::Pending => swarm::SwarmCriterionStatus::Pending,
        verify::VerificationStatus::Running => swarm::SwarmCriterionStatus::Running,
        verify::VerificationStatus::Passed => swarm::SwarmCriterionStatus::Passed,
        verify::VerificationStatus::Failed => swarm::SwarmCriterionStatus::Failed,
        verify::VerificationStatus::Blocked => swarm::SwarmCriterionStatus::Blocked,
        verify::VerificationStatus::RequiresUserCheck => {
            swarm::SwarmCriterionStatus::RequiresUserConfirmation
        }
        verify::VerificationStatus::NotAvailable => swarm::SwarmCriterionStatus::Unavailable,
    }
}

fn worktree_for_task<'a>(
    workspace: &'a records::Workspace,
    run: &swarm::SwarmRunRecord,
    task_id: &str,
) -> Option<&'a worktrees::WorktreeRecord> {
    workspace.swarm_worktrees.iter().find(|record| {
        record.workspace_configuration_id == run.workspace_configuration_id
            && record.proposal_id == run.proposal_id
            && record.task_id == task_id
            && record.state == worktrees::WorktreeState::Active
    })
}

fn create_swarm_criteria(
    workspace: &mut records::Workspace,
    run: &swarm::SwarmRunRecord,
    proposal: &manager::SwarmProposalRecord,
    task_id: &str,
    root: &Path,
) -> Result<(), String> {
    if workspace
        .swarm_verification_criteria
        .iter()
        .any(|entry| entry.swarm_id == run.id && entry.task_id == task_id && entry.required)
    {
        return Ok(());
    }
    let task = swarm::task_for(proposal, task_id)?;
    let context = context::build(root, &task.objective, &ContextLimits::default());
    let checks = verify::plan_checks(task_id, &task.proof_requirements, &context);
    let now = store::now_millis();
    for (index, check) in checks.into_iter().enumerate() {
        let automatic = check.verification_type.is_automatic();
        let status = if !automatic {
            swarm::SwarmCriterionStatus::RequiresUserConfirmation
        } else if check.command.is_empty() {
            swarm::SwarmCriterionStatus::Unavailable
        } else {
            swarm::SwarmCriterionStatus::Pending
        };
        workspace
            .swarm_verification_criteria
            .push(swarm::SwarmVerificationCriterion {
                id: format!("svc_{}_{}", swarm_token(task_id), index),
                swarm_id: run.id.clone(),
                task_id: task_id.to_string(),
                criterion_type: check.verification_type.label().to_string(),
                command: (!check.command.is_empty()).then_some(check.command),
                description: check.description,
                required: true,
                status,
                run_number: 0,
                commit: None,
                summary: if status == swarm::SwarmCriterionStatus::Unavailable {
                    "Required check is unavailable; convert it to a manual confirmation to continue."
                        .to_string()
                } else {
                    String::new()
                },
                output: String::new(),
                created_at: now,
                finished_at: None,
            });
    }
    Ok(())
}

fn inspect_swarm_diff(
    root: &Path,
    base_commit: &str,
    task: &manager::ManagerTask,
    report: Option<&swarm::SwarmCompletionReport>,
) -> (swarm::SwarmCriterionStatus, String, String) {
    let files = match worktrees::changed_files(root, base_commit) {
        Ok(files) => files,
        Err(error) => return (swarm::SwarmCriterionStatus::Blocked, error, String::new()),
    };
    if files.is_empty() && worktrees::task_is_writable(task) {
        return (
            swarm::SwarmCriterionStatus::Failed,
            "The writable assignment produced no committed diff.".to_string(),
            String::new(),
        );
    }
    let outside_scope: Vec<_> = files
        .iter()
        .filter(|file| {
            !task.allowed_scope.is_empty()
                && !task
                    .allowed_scope
                    .iter()
                    .any(|allowed| file == &allowed || file.starts_with(&format!("{allowed}/")))
        })
        .cloned()
        .collect();
    let protected: Vec<_> = files
        .iter()
        .filter(|file| {
            task.prohibited_scope
                .iter()
                .any(|blocked| file == &blocked || file.starts_with(&format!("{blocked}/")))
        })
        .cloned()
        .collect();
    let canonical_root = fs::canonicalize(root).ok();
    let escaping_symlinks: Vec<_> = files
        .iter()
        .filter(|file| {
            let candidate = root.join(file);
            fs::symlink_metadata(&candidate)
                .ok()
                .is_some_and(|metadata| metadata.file_type().is_symlink())
                && fs::canonicalize(&candidate).ok().is_none_or(|resolved| {
                    canonical_root
                        .as_ref()
                        .is_none_or(|root| !resolved.starts_with(root))
                })
        })
        .cloned()
        .collect();
    let diff = worktrees::diff_text(root, base_commit).unwrap_or_default();
    let redacted = credentials::redact(&diff);
    let secret_found = redacted != diff;
    let mismatch = report
        .map(|report| {
            let claimed: std::collections::BTreeSet<_> = report.files_changed.iter().collect();
            let actual: std::collections::BTreeSet<_> = files.iter().collect();
            claimed != actual
        })
        .unwrap_or(false);
    if !outside_scope.is_empty()
        || !protected.is_empty()
        || !escaping_symlinks.is_empty()
        || secret_found
    {
        let summary = format!(
            "Diff rejected. Out of scope: {}. Protected: {}. Escaping symlinks: {}. Secret-shaped content: {}.",
            outside_scope.join(", "),
            protected.join(", "),
            escaping_symlinks.join(", "),
            if secret_found { "yes" } else { "no" }
        );
        return (swarm::SwarmCriterionStatus::Failed, summary, redacted);
    }
    let summary = if mismatch {
        "Diff passed scope checks, but the completion report's filesChanged claim did not match the actual branch diff."
    } else {
        "The committed diff stayed within the approved scope and protected paths were untouched."
    };
    (
        swarm::SwarmCriterionStatus::Passed,
        summary.to_string(),
        files.join("\n"),
    )
}

/// Puts something ProofSwarm itself has to say into the feed.
///
/// `escalated` rather than `queued`, so it is shown to the operator and never
/// typed into a pane: the swarm explaining itself must not become more traffic
/// for the swarm to answer. Repeats are suppressed by content hash, because the
/// same condition is usually reported on several consecutive polls.
///
/// `priority` is `High` only when the run has actually stopped and a person has
/// to act. A note about one message that did not make it through is a fact
/// about the transport: worth saying, not worth a red banner with an
/// Acknowledge button on top of the conversation the operator came to read.
// Eight plain values, each of which is one column of the record being written.
// Bundling them into a struct would add a type whose only job is to be
// unpacked again at the single place it is built.
#[allow(clippy::too_many_arguments)]
fn note_in_feed(
    workspace: &mut records::Workspace,
    swarm_id: &str,
    recipients: Vec<String>,
    subject: &str,
    content: String,
    task_id: &str,
    priority: swarm::MessagePriority,
    // Whether the recipients should also be *told*, by having this typed into
    // their panes, rather than it only appearing in the operator's feed. Most
    // notices are about the swarm and are for the person watching it; a notice
    // about a mistake one agent made is for that agent, because it is the only
    // one that can do anything about it.
    deliver: bool,
) -> bool {
    let hash = swarm::stable_hash(&[swarm_id, subject, &content]);
    let now = store::now_millis();
    // Deduped within a window rather than for all time. An unwindowed hash
    // meant a condition that recurs — a pane emitting an empty frame every
    // poll, a second recovery after a second app restart — was reported once
    // and then never again, which reads as though it stopped happening.
    if workspace.swarm_messages.iter().any(|message| {
        message.content_hash == hash
            && now.saturating_sub(message.created_at) < REPEATED_NOTICE_COOLDOWN_MS
    }) {
        return false;
    }
    workspace.swarm_messages.push(swarm::AgentMessage {
        id: format!("msg_{}_{}", store::now_millis(), hash),
        swarm_id: swarm_id.to_string(),
        sender_agent_id: None,
        user_origin: false,
        recipient_agent_ids: recipients,
        message_type: swarm::AgentMessageType::ClarificationNeeded,
        subject: subject.to_string(),
        content,
        related_task_ids: vec![task_id.to_string()],
        related_criterion_ids: Vec::new(),
        priority,
        created_at: store::now_millis(),
        acknowledged_at: None,
        version: 1,
        content_hash: hash,
        hop_count: 0,
        delivery_state: if deliver { "queued" } else { "escalated" }.to_string(),
        delivered_recipient_ids: Vec::new(),
    });
    true
}

/// The end of a poll, where a prompt waiting for a person will be.
///
/// Wide enough to hold a prompt and the line of explanation above it, narrow
/// enough that a phrase buried in a paragraph of an agent's own prose is not
/// mistaken for one.
/// Types one block into a pane, reporting whether the whole of it landed.
///
/// A partial write leaves a fragment in the pane and returns false, so the
/// caller records nothing and the next pass sends the block again — a fragment
/// followed by the whole message is recoverable, whereas a message marked
/// delivered that never arrived is not.
fn type_into_pane(app: &AppHandle, session_id: &str, runtime_id: &str, block: &str) -> bool {
    let Some(session) = session_manager(app).get_session(session_id) else {
        return false;
    };
    if session.runtime_id != runtime_id || !session.status.is_live() {
        return false;
    }
    // ProofSwarm stores the short operator message in its feed. Resolve a
    // leading skill command only at the exact recipient session, where the
    // recipient's provider and working directory are known; this keeps one
    // shared message from being falsely attributed to another provider.
    let delivered =
        if block.trim_start().starts_with('/') && !block.trim_start().starts_with("//") {
            let project_path = session.working_directory.clone();
            let detections = runtime::detect_all();
            match skills::resolve_skill_invocation(
                runtime_id,
                project_path.as_deref(),
                block,
                &detections,
                false,
            ) {
                skills::SkillResolution::Resolved { invocation } => invocation.provider_text,
                skills::SkillResolution::NotSkill { provider_text, .. } => provider_text,
                skills::SkillResolution::Ambiguous { .. }
                | skills::SkillResolution::Invalid { .. } => return false,
            }
        } else {
            block.to_string()
        };
    for step in execute::submission_steps(runtime_id, &delivered) {
        if session_manager(app)
            .write_input(session_id, &step.bytes)
            .is_err()
        {
            return false;
        }
        if step.settle_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(step.settle_ms));
        }
    }
    true
}

/// Turns envelopes one agent produced into messages in the run's conversation.
///
/// Shared by both places an envelope can come from — the outbox files an agent
/// writes, and the blocks a pane prints — so a message means the same thing
/// however it arrived, and the rate-limit and unroutable arms cannot drift
/// apart between the two.
fn route_agent_envelopes(
    workspace: &mut records::Workspace,
    run: &mut swarm::SwarmRunRecord,
    sender: &swarm::SwarmAgentRecord,
    envelopes: Vec<swarm::MessageEnvelope>,
) -> bool {
    if envelopes.is_empty() {
        return false;
    }
    let mut changed = false;
    // Cloned once for this agent's poll and kept in step below. A fresh deep
    // clone of the whole run history per envelope made a busy poll quadratic in
    // the conversation's length — while holding the global workspace lock.
    let mut existing: Vec<swarm::AgentMessage> = workspace
        .swarm_messages
        .iter()
        .filter(|message| message.swarm_id == run.id)
        .cloned()
        .collect();

    for envelope in envelopes {
        let message_type = envelope.message_type;
        let fallback_subject = envelope.subject.clone();
        let fallback_content = envelope.content.clone();
        let agents: Vec<_> = workspace
            .swarm_agents
            .iter()
            .filter(|agent| agent.swarm_id == run.id)
            .cloned()
            .collect();
        let tasks: Vec<_> = workspace
            .swarm_tasks
            .iter()
            .filter(|task| task.swarm_id == run.id)
            .cloned()
            .collect();
        match swarm::make_message(
            &run.id,
            Some(sender),
            false,
            envelope,
            &agents,
            &tasks,
            &existing,
        ) {
            Ok(message) => {
                swarm::trace_transport(
                    &sender.handle,
                    "envelope-routed",
                    &message.subject,
                    &format!(
                        "id={}; type={:?}; recipients={}",
                        message.id,
                        message.message_type,
                        message.recipient_agent_ids.join(",")
                    ),
                );
                existing.push(message.clone());
                workspace.swarm_messages.push(message);
                changed = true;
                if message_type == swarm::AgentMessageType::DependencyReady {
                    if let Some(task) = workspace.swarm_tasks.iter_mut().find(|task| {
                        task.swarm_id == run.id
                            && task.id == sender.task_id
                            && task.status == swarm::SwarmTaskStatus::InProgress
                    }) {
                        let _ = swarm::transition(
                            task,
                            swarm::SwarmTaskStatus::AwaitingVerification,
                            "The agent claimed dependency readiness; verification remains required.",
                        );
                    }
                }
            }
            // Backpressure, not a fault. This message is dropped and the sender
            // is told why, so it can slow down or say it another way; the agent
            // keeps its status and the run keeps running. Wedging on a rate
            // limit was a much larger failure than the limit it enforced:
            // `can_receive` is false for a wedged agent, so throttling a
            // coordinator also made it unreachable, which ends the run. Only the
            // task budget below — a hard total, not a rate — pauses anything.
            Err(error) if error.contains("rate-limited") => {
                swarm::trace_transport(
                    &sender.handle,
                    "envelope-throttled",
                    &fallback_subject,
                    &error,
                );
                changed |= note_in_feed(
                    workspace,
                    &run.id,
                    vec![sender.id.clone()],
                    "Slow down",
                    // The handle is here so two agents throttled inside the
                    // same cooldown are two notices rather than one: the
                    // notice is deduplicated on its text, and without it the
                    // second agent to be throttled is never told.
                    format!(
                        "{error} {}'s last message was not delivered. Keep working, batch what you have to say, and send one message when you have something a teammate needs.",
                        sender.handle,
                    ),
                    &sender.task_id,
                    swarm::MessagePriority::Normal,
                    true,
                );
            }
            Err(error) if error.contains("message budget") => {
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter_mut()
                    .find(|agent| agent.id == sender.id && agent.swarm_id == run.id)
                {
                    if agent.status != swarm::SwarmAgentStatus::Wedged {
                        swarm::set_agent_status(
                            agent,
                            swarm::SwarmAgentStatus::Wedged,
                            store::now_millis(),
                        );
                        changed = true;
                    }
                }
                run.status = swarm::SwarmRunStatus::Blocked;
                let recipients: Vec<_> = agents.iter().map(|agent| agent.id.clone()).collect();
                changed |= note_in_feed(
                    workspace,
                    &run.id,
                    recipients,
                    "Coordination paused",
                    error,
                    &sender.task_id,
                    swarm::MessagePriority::High,
                    false,
                );
            }
            Err(error)
                if !error.contains("Duplicate message suppressed")
                    && !error.contains("coordination cycle") =>
            {
                swarm::trace_transport(
                    &sender.handle,
                    "envelope-refused",
                    &fallback_subject,
                    &error,
                );
                let content = format!("{fallback_content}\n\nThis message was not routed: {error}");
                let recorded = swarm::raw_agent_messages(
                    &run.id,
                    sender,
                    if fallback_subject.is_empty() {
                        "Unroutable message"
                    } else {
                        &fallback_subject
                    },
                    &content,
                    &sender.task_id,
                    &existing,
                );
                if !recorded.is_empty() {
                    existing.extend(recorded.iter().cloned());
                    workspace.swarm_messages.extend(recorded);
                    changed = true;
                }
            }
            Err(_) => {}
        }
    }
    changed
}

/// Advances one swarm and returns a dashboard only when the pass changed
/// something observable. A no-op heartbeat returns `None`, so the renderer
/// does not deserialize and reconcile a full dashboard just to discover that
/// it is identical to the one it already has.
///
/// The dashboard is built from that same in-memory workspace rather than from a
/// fresh `load_workspace`: the caller polls this several times a second, and
/// reading the whole file back off disk and parsing it again — immediately after
/// writing it — was the largest per-poll cost in the feature.
fn advance_swarm_blocking(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<Option<SwarmDashboard>, String> {
    // Switching a pane's capture on or off, and clearing its buffer, cannot be
    // undone — but this closure runs inside a transaction that can still roll
    // back, and did: a later agent's error discarded the cursor reset while the
    // buffer had already been cleared, leaving a gated pane with its capture on
    // and a stale cursor, which is how a trust prompt reached the conversation.
    // The intent is collected here and applied only once the write has landed.
    let mut deferred_capture: Vec<(String, bool)> = Vec::new();
    let advanced = with_workspace_if_changed(app, |workspace| {
        let Some(mut run) = current_swarm_run(workspace, workspace_configuration_id) else {
            return Ok((
                Some(swarm_dashboard_from(
                    app,
                    workspace,
                    workspace_configuration_id,
                )?),
                false,
            ));
        };
        if matches!(
            run.status,
            swarm::SwarmRunStatus::Closed | swarm::SwarmRunStatus::Cancelled
        ) {
            return Ok((
                Some(swarm_dashboard_from(
                    app,
                    workspace,
                    workspace_configuration_id,
                )?),
                false,
            ));
        }
        let mut changed = false;
        // A direct squad has no proposal: the operator approved it by launching
        // it. Everything downstream that needs one is gated on a task, and a
        // squad has no tasks, so `None` never reaches a place that unwraps it.
        let proposal = if run.proposal_id.is_empty() {
            None
        } else {
            Some(
                workspace
                    .swarm_proposals
                    .iter()
                    .find(|entry| {
                        entry.id == run.proposal_id && entry.version == run.proposal_version
                    })
                    .cloned()
                    .ok_or_else(|| "The run's approved proposal is missing.".to_string())?,
            )
        };
        let project = workspace
            .projects
            .iter()
            .find(|entry| entry.id == run.project_id)
            .cloned()
            .ok_or_else(|| "The run's project is missing.".to_string())?;
        let verified_snapshots: Vec<_> = workspace
            .swarm_tasks
            .iter()
            .filter(|task| {
                task.swarm_id == run.id && task.status == swarm::SwarmTaskStatus::Verified
            })
            .cloned()
            .collect();
        let mut invalidated = std::collections::BTreeSet::new();
        for task in verified_snapshots {
            let root = worktree_for_task(workspace, &run, &task.id)
                .map(|record| PathBuf::from(&record.path))
                .unwrap_or_else(|| PathBuf::from(&project.canonical_path));
            if worktrees::head(&root).ok().as_deref() != task.verified_commit.as_deref() {
                invalidated.insert(task.id.clone());
                if let Some(stored) = workspace
                    .swarm_tasks
                    .iter_mut()
                    .find(|entry| entry.swarm_id == run.id && entry.id == task.id)
                {
                    stored.verified_commit = None;
                    let _ = swarm::transition(
                        stored,
                        swarm::SwarmTaskStatus::InProgress,
                        "New commits invalidated verification of the exact prior commit.",
                    );
                    changed = true;
                }
                for criterion in
                    workspace
                        .swarm_verification_criteria
                        .iter_mut()
                        .filter(|criterion| {
                            criterion.swarm_id == run.id
                                && criterion.task_id == task.id
                                && criterion.required
                        })
                {
                    criterion.required = false;
                    changed = true;
                }
            }
        }
        if !invalidated.is_empty() {
            for task in workspace.swarm_tasks.iter_mut().filter(|task| {
                task.swarm_id == run.id
                    && task
                        .dependencies
                        .iter()
                        .any(|dependency| invalidated.contains(dependency))
                    && !matches!(
                        task.status,
                        swarm::SwarmTaskStatus::Cancelled | swarm::SwarmTaskStatus::Failed
                    )
            }) {
                let _ = swarm::transition(
                    task,
                    swarm::SwarmTaskStatus::Blocked,
                    "An upstream verified commit changed; downstream gating was invalidated.",
                );
                changed = true;
            }
            run.status = swarm::SwarmRunStatus::Blocked;
        }
        let agent_ids: Vec<String> = workspace
            .swarm_agents
            .iter()
            .filter(|agent| agent.swarm_id == run.id)
            .map(|agent| agent.id.clone())
            .collect();
        let mut recovered_agents = Vec::new();

        for agent_id in agent_ids {
            let Some(agent_snapshot) = workspace
                .swarm_agents
                .iter()
                .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                .cloned()
            else {
                continue;
            };
            // Read before anything about the pane is examined, and above the
            // session check rather than below it. An agent that has been sitting
            // on a permission prompt, or whose capture is switched off, or whose
            // process has already exited, may still have written a message
            // before that happened — and the whole point of moving the transport
            // onto the filesystem is that a message no longer depends on the
            // state of a terminal to arrive. Reading this only for agents with a
            // live session threw away exactly the message that matters most: the
            // report a builder writes and then exits on.
            if !agent_snapshot.board_dir.is_empty() {
                let (envelopes, rejected) = swarm::read_outbox(&agent_snapshot.board_dir);
                swarm::trace_transport(
                    &agent_snapshot.handle,
                    "outbox-swept",
                    "",
                    &format!(
                        "envelopes={}; rejected={}; board={}",
                        envelopes.len(),
                        rejected.len(),
                        agent_snapshot.board_dir
                    ),
                );
                changed |= route_agent_envelopes(workspace, &mut run, &agent_snapshot, envelopes);
                for reason in rejected {
                    // Told to the agent that wrote it, not just logged: a
                    // malformed envelope is the one failure the sender can fix,
                    // and it has no other way to learn that nothing arrived.
                    changed |= note_in_feed(
                        workspace,
                        &run.id,
                        vec![agent_snapshot.id.clone()],
                        "A message you wrote could not be read",
                        format!(
                            "ProofSwarm could not parse one of your outbox files, so it was not sent to anyone. It has been renamed with a `.rejected` suffix and left in your outbox. Write the fixed message as a new file.\n\n{reason}"
                        ),
                        &agent_snapshot.task_id,
                        swarm::MessagePriority::Normal,
                        true,
                    );
                }
            }

            // Everything past here is about the pane. An agent that has none is
            // done contributing to it, but its outbox was already swept above.
            let Some(session_id) = agent_snapshot.runtime_session_id.as_deref() else {
                continue;
            };

            let session = session_manager(app).get_session(session_id);
            let terminal_status =
                swarm::terminal_agent_status(session.as_ref().map(|record| record.status));
            // A session the manager has no record of is a pane that is gone,
            // not one that is quietly still working: after an app relaunch
            // every record is missing, and reading that as "unchanged" left the
            // workspace saying "Swarm connected" over five dead terminals.
            if session.is_none()
                && !matches!(
                    agent_snapshot.status,
                    swarm::SwarmAgentStatus::Exited
                        | swarm::SwarmAgentStatus::Failed
                        | swarm::SwarmAgentStatus::Stopped
                )
            {
                recovered_agents.push(if agent_snapshot.handle.is_empty() {
                    agent_snapshot.role.label().to_string()
                } else {
                    agent_snapshot.handle.clone()
                });
            }
            // A gated pane has its capture switched off, so nothing below can
            // read it. The operator is free to answer the prompt in the
            // terminal itself rather than pressing "I handled it" — and when
            // they do, nothing was watching: the agent stayed blocked with its
            // capture off for the rest of the run, unable to be parsed, briefed
            // or messaged. Once the pane has gone quiet again, switch capture
            // back on and let the next poll read it. The buffer is cleared, so
            // no part of the prompt can survive into the conversation.
            //
            // Only when the session is still there. A gated agent whose process
            // is gone — every agent of every restored run, since the session
            // table is empty by definition after a relaunch — has nothing to
            // re-enable, and treating it as if it did meant the whole advance
            // pass ended in "That session does not exist" on every poll: the
            // swarm was reported stalled and nothing was ever briefed,
            // delivered or parsed again. It falls through instead, so the
            // terminal reconciliation below can move it to Exited, which is
            // what puts a Restart button back on its card.
            if swarm::waits_for_operator(agent_snapshot.status)
                && session_manager(app).capture_snapshot(session_id).is_none()
                && session_manager(app).has_session(session_id)
            {
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter_mut()
                    .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                {
                    agent.output_cursor = 0;
                    changed = true;
                    deferred_capture.push((session_id.to_string(), true));
                }
                continue;
            }

            let Some((fresh, truncated, dropped, total_chars)) = session_manager(app)
                .capture_snapshot_from(session_id, agent_snapshot.output_cursor)
            else {
                if let Some(status) = terminal_status {
                    if let Some(agent) = workspace
                        .swarm_agents
                        .iter_mut()
                        .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                    {
                        changed |= swarm::set_agent_status(agent, status, store::now_millis());
                    }
                }
                continue;
            };
            // The stored cursor is an offset into the whole stream, so an
            // overflow that drops the front of the buffer shifts it rather
            // than resetting it. Resetting is what made every envelope
            // re-parse on every poll for the rest of the run.
            //
            // `dropped` comes from the same snapshot as the text, not a second
            // read: sampling them apart let the buffer overflow in between, and
            // the cursor then advanced past output that had never been parsed —
            // permanently, and with no truncation signal to show for it.
            let cursor = agent_snapshot
                .output_cursor
                .saturating_sub(dropped)
                .min(total_chars);
            let lost = dropped.saturating_sub(agent_snapshot.output_cursor);
            // A pane that floods keeps losing output on every poll, and one
            // notice per poll is a feed of nothing but notices — which buries
            // the loss it exists to report. At most one per agent per cooldown,
            // and it carries the running total from the session rather than
            // this poll's delta, so a suppressed window is still accounted for
            // by the next notice rather than silently dropped.
            let now = store::now_millis();
            let recently_warned = workspace.swarm_messages.iter().any(|message| {
                message.swarm_id == run.id
                    && message.sender_agent_id.as_deref() == Some(agent_snapshot.id.as_str())
                    && message.subject.starts_with(TRUNCATION_NOTICE_SUBJECT)
                    && now.saturating_sub(message.created_at) < TRUNCATION_NOTICE_COOLDOWN_MS
            });
            if truncated && lost > 0 && !recently_warned {
                let existing: Vec<_> = workspace
                    .swarm_messages
                    .iter()
                    .filter(|message| message.swarm_id == run.id)
                    .cloned()
                    .collect();
                let notice = format!(
                    "The terminal produced output faster than FlagForge AI could ingest it. {dropped} character{} have rolled out of this pane's capture buffer so far, {lost} of them before they could be read; the retained tail follows as separate raw output.",
                    if dropped == 1 { "" } else { "s" },
                );
                let recorded = swarm::raw_agent_messages(
                    &run.id,
                    &agent_snapshot,
                    TRUNCATION_NOTICE_SUBJECT,
                    &notice,
                    &agent_snapshot.task_id,
                    &existing,
                );
                if !recorded.is_empty() {
                    workspace.swarm_messages.extend(recorded);
                    changed = true;
                }
            }
            if !fresh.is_empty() {
                let trace_source = format!("{}:{}", agent_snapshot.handle, session_id);
                swarm::trace_transport(
                    &trace_source,
                    "pty-fresh-before-parse",
                    &fresh,
                    &format!("cursor={cursor}; dropped={dropped}; capturedChars={total_chars}"),
                );
                // What the pane is *showing*, cut at the last screen clear and
                // with the escapes removed — the same view every other prompt
                // check in this file uses. The old 400-raw-character window
                // was far too small: a first poll is tens of thousands of
                // characters of repaint, so the trust dialog sitting on screen
                // fell outside it and the agent was declared Ready.
                let visible_tail = tail_of(&fresh);
                // An agent that has never been briefed has said nothing, so it
                // cannot be quoting a prompt back at us — the whole buffer is
                // the CLI's own startup and every marker in it is real. Once
                // briefed the check narrows to the tail again, so an agent
                // writing "do you want to" in an ordinary report cannot wedge
                // itself. Detecting a gate clears the capture, so scanning
                // widely here can never become sticky.
                let unbriefed = agent_snapshot.prompt_dispatched_at.is_none();
                let auth_scope: &str = if unbriefed { &fresh } else { &visible_tail };
                // An agent that has never been briefed has printed nothing but
                // its CLI's own startup, so the whole buffer is fair evidence.
                // Once it is working, only the bottom of the screen is: the
                // rest is whatever it has been reading.
                let prompt_scope = if unbriefed {
                    fresh.clone()
                } else {
                    prompt_window(&visible_tail)
                };
                let gate = if output_mentions(auth_scope, AUTH_MARKERS) {
                    Some(swarm::SwarmAgentStatus::NeedsLogin)
                } else if awaiting_person(&prompt_scope) {
                    // "untrusted" and "distrust" contain "trust", so the
                    // discrimination asks whether the pane is asking *about*
                    // trusting rather than whether the word appears at all.
                    if output_mentions(&prompt_scope, &["do you trust", "quick safety check"]) {
                        Some(swarm::SwarmAgentStatus::NeedsTrust)
                    } else {
                        Some(swarm::SwarmAgentStatus::NeedsPermission)
                    }
                } else {
                    None
                };

                // Suppression and the status transition are two decisions, and
                // conflating them is what persisted the trust dialog. A pane
                // that is still painting its prompt has not settled, so the
                // transition correctly waits — but its buffer is the prompt
                // either way and must never be parsed or stored, settled or not.
                if let Some(gated) = gate {
                    // Login and permission streams remain visible in xterm but
                    // are never retained for parsing or proof export.
                    if let Some(agent) = workspace
                        .swarm_agents
                        .iter_mut()
                        .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                    {
                        agent.output_cursor = 0;
                        agent.last_activity_at = store::now_millis();
                        // Published as soon as the prompt is on screen, not
                        // once the pane stops repainting. A CLI showing a trust
                        // question keeps a spinner running beside it, so it may
                        // never settle — and waiting for that left all five
                        // agents stuck on "Connecting", with the banner that
                        // tells the operator to go and answer never appearing.
                        // Suppression already protects the conversation; this
                        // is what tells the person their squad needs them.
                        swarm::set_agent_status(agent, gated, store::now_millis());
                        changed = true;
                        deferred_capture.push((session_id.to_string(), false));
                    }
                    continue;
                }

                // Only a pane that was never gated may promote itself. A pane
                // that *is* gated leaves that state when the operator says so —
                // "I handled it", or a restart — and not because its dialog
                // stopped redrawing. Inferring it from quiet reopened the worst
                // defect this file has had: the mission typed into an
                // un-dismissed trust prompt, where the first keystroke answers
                // it and the rest is thrown away.
                let next_status = if agent_snapshot.status == swarm::SwarmAgentStatus::Launching
                    && session_manager(app).output_settled(session_id, 700)
                {
                    Some(swarm::SwarmAgentStatus::Ready)
                } else if swarm::waits_for_operator(agent_snapshot.status) {
                    // This pane was gated, its capture was switched back on
                    // above, and what it is printing now has no prompt in it.
                    // Either the operator answered in the terminal itself —
                    // which the "I handled it" button exists for but nobody is
                    // obliged to use — or the phrase that gated it was never a
                    // prompt. Without this the agent stayed blocked for the rest
                    // of the run: unparsed, never briefed, and with every
                    // message addressed to it queued behind a dialog that was
                    // not on screen. A real prompt is still on screen on the
                    // next poll and gates it again, so recovering costs one
                    // interval and nothing else.
                    Some(swarm::SwarmAgentStatus::Ready)
                } else {
                    None
                };
                let parsed = swarm::parse_envelopes_from(&fresh, &trace_source);
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter_mut()
                    .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                {
                    // Only past what parsed. An envelope straddling this poll
                    // boundary stays in front of the cursor and is read whole
                    // once its other half arrives.
                    agent.output_cursor = dropped + cursor + parsed.consumed;
                    agent.last_activity_at = store::now_millis();
                    if let Some(status) = next_status {
                        swarm::set_agent_status(agent, status, store::now_millis());
                    }
                    changed = true;
                }

                // `parsed.messages` is deliberately dropped, and what a pane
                // printed is no longer stored as something the agent said.
                //
                // A CLI's own screen — its banner, its spinner, the composer
                // echoing back the briefing that was pasted into it — is not a
                // message. Recovering sentences from a repainted grid filled
                // the operator's conversation with `B`, `33`, `44` and
                // `[Pasted text #1 +163 lines]`, and in a whole five-agent run
                // it recovered no real envelope at all: not one. The screen is
                // still there in full under Terminals, which is where a screen
                // belongs, and messages arrive as files now — see `read_outbox`.
                //
                // Dropping the parsed messages is also what lets a briefing
                // show a worked example addressed to a real teammate. While the
                // pane was a channel it could not: the pane echoes the briefing,
                // so the example was a message ProofSwarm sent to itself in that
                // agent's name, and the examples had to be written to
                // placeholders nobody could copy.
                for envelope in parsed.reports {
                    if workspace.swarm_completion_reports.iter().any(|report| {
                        report.swarm_id == run.id
                            && report.assignment_id == agent_snapshot.task_id
                            && report.prompt_version == agent_snapshot.prompt_version
                    }) {
                        continue;
                    }
                    let report = swarm::SwarmCompletionReport {
                        id: store::unique_id("scr"),
                        swarm_id: run.id.clone(),
                        assignment_id: agent_snapshot.task_id.clone(),
                        session_id: session_id.to_string(),
                        prompt_version: agent_snapshot.prompt_version,
                        summary: credentials::redact(&envelope.summary)
                            .chars()
                            .take(2_000)
                            .collect(),
                        files_changed: envelope
                            .files_changed
                            .into_iter()
                            .take(200)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        commands_run: envelope
                            .commands_run
                            .into_iter()
                            .take(100)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        checks: envelope
                            .checks
                            .into_iter()
                            .take(100)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        unresolved_problems: envelope
                            .unresolved_problems
                            .into_iter()
                            .take(100)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        claimed_evidence: envelope
                            .claimed_evidence
                            .into_iter()
                            .take(100)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        handoff_notes: envelope
                            .handoff_notes
                            .into_iter()
                            .take(100)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        run_instructions_suggested: envelope
                            .run_instructions_suggested
                            .into_iter()
                            .take(50)
                            .map(|value| credentials::redact(&value))
                            .collect(),
                        status: envelope.status,
                        received_at: store::now_millis(),
                    };
                    workspace.swarm_completion_reports.push(report);
                    changed = true;
                    if let Some(task) = workspace
                        .swarm_tasks
                        .iter_mut()
                        .find(|task| task.swarm_id == run.id && task.id == agent_snapshot.task_id)
                    {
                        if task.status == swarm::SwarmTaskStatus::InProgress {
                            let _ = swarm::transition(
                                task,
                                swarm::SwarmTaskStatus::AwaitingVerification,
                                "The agent filed a completion claim; no claim is proof.",
                            );
                        }
                    }
                    if let Some(agent) = workspace
                        .swarm_agents
                        .iter_mut()
                        .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                    {
                        swarm::set_agent_status(
                            agent,
                            swarm::SwarmAgentStatus::AwaitingVerification,
                            store::now_millis(),
                        );
                    }
                }
            } else if agent_snapshot.status == swarm::SwarmAgentStatus::Launching
                && session_manager(app).output_settled(session_id, 700)
            {
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter_mut()
                    .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                {
                    if agent.status != swarm::SwarmAgentStatus::Ready {
                        changed |= swarm::set_agent_status(
                            agent,
                            swarm::SwarmAgentStatus::Ready,
                            store::now_millis(),
                        );
                    }
                }
            }

            // Applied last, and only after this poll has read, parsed and
            // stored everything the pane produced. A process that exits between
            // two polls leaves its final envelope in the capture buffer, and
            // marking the agent ended before reading it discarded that last
            // message — usually the completion report the whole run was for.
            //
            // The status itself is never `Completed`: an exit is an exit, and
            // only verification may call work successful.
            if let Some(status) = terminal_status {
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter_mut()
                    .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
                {
                    changed |= swarm::set_agent_status(agent, status, store::now_millis());
                }
            }
        }

        if !recovered_agents.is_empty() {
            recovered_agents.sort();
            changed |= note_in_feed(
                workspace,
                &run.id,
                Vec::new(),
                "Swarm recovered after app restart",
                format!(
                    "FlagForge AI could not reattach {} terminal pane(s) after restart: {}. Their status was changed to Exited; restart any agent that still has work to do.",
                    recovered_agents.len(),
                    recovered_agents.join(", ")
                ),
                "",
                swarm::MessagePriority::High,
                false,
            );
        }

        // A squad agent has no task to be Ready, so it qualifies on its own:
        // its preamble is the whole of its brief, and it is dispatched by the
        // same idle-aware, exactly-once path an approved task prompt is.
        let squad = run.proposal_id.is_empty();
        // Nobody is briefed until the coordinator's own briefing has actually
        // been typed into its pane, which is what `prompt_dispatched_at`
        // records — set only after `type_into_pane` reports the whole block
        // landed.
        let coordinator_pending =
            squad && swarm::coordinator_unbriefed(&workspace.swarm_agents, &run.id);
        let dispatch_ids: Vec<String> = workspace
            .swarm_agents
            .iter()
            .filter(|agent| {
                agent.swarm_id == run.id
                    && agent.status == swarm::SwarmAgentStatus::Ready
                    && agent.prompt_dispatched_at.is_none()
            })
            .filter(|agent| !coordinator_pending || agent.role == manager::ManagerRole::Coordinator)
            .filter(|agent| {
                squad
                    || workspace.swarm_tasks.iter().any(|task| {
                        task.swarm_id == run.id
                            && task.id == agent.task_id
                            && task.status == swarm::SwarmTaskStatus::Ready
                    })
            })
            .map(|agent| agent.id.clone())
            .collect();
        for agent_id in dispatch_ids {
            let agent = workspace
                .swarm_agents
                .iter()
                .find(|entry| entry.id == agent_id && entry.swarm_id == run.id)
                .cloned()
                .ok_or_else(|| "A ready agent disappeared.".to_string())?;
            let prompt = if squad {
                let roster: Vec<_> = workspace
                    .swarm_agents
                    .iter()
                    .filter(|entry| entry.swarm_id == run.id)
                    .cloned()
                    .collect();
                squad_preamble(&run, &roster, &agent)
            } else {
                let proposal = proposal
                    .as_ref()
                    .ok_or_else(|| "The run's approved proposal is missing.".to_string())?;
                let task = swarm::task_for(proposal, &agent.task_id)?;
                if run.approved_prompt_versions.get(&task.id) != Some(&task.prompt_version)
                    || agent.prompt_version != task.prompt_version
                {
                    return Err(
                        "A prompt changed after approval. Re-approve before launch.".to_string()
                    );
                }
                task.generated_prompt.clone()
            };
            let session_id = agent
                .runtime_session_id
                .as_deref()
                .ok_or_else(|| "That agent has no visible terminal session.".to_string())?;
            if !session_manager(app).output_settled(session_id, 700) {
                continue;
            }
            // A pane that will not take the briefing is left undispatched for
            // the next pass rather than failing the whole pass: propagating here
            // threw away the record of every agent already briefed above, and
            // they were briefed again a poll later.
            if !type_into_pane(app, session_id, &agent.runtime_id, &prompt) {
                continue;
            }
            if let Some(stored) = workspace
                .swarm_agents
                .iter_mut()
                .find(|entry| entry.id == agent_id && entry.swarm_id == run.id)
            {
                stored.prompt_dispatched_at = Some(store::now_millis());
                swarm::set_agent_status(
                    stored,
                    swarm::SwarmAgentStatus::Working,
                    store::now_millis(),
                );
                changed = true;
            }
            if let Some(stored) = workspace
                .swarm_tasks
                .iter_mut()
                .find(|entry| entry.swarm_id == run.id && entry.id == agent.task_id)
            {
                swarm::transition(
                    stored,
                    swarm::SwarmTaskStatus::Assigned,
                    "The approved prompt was bound to a visible session.",
                )?;
                swarm::transition(
                    stored,
                    swarm::SwarmTaskStatus::InProgress,
                    "The approved prompt was submitted exactly once.",
                )?;
                changed = true;
            }
        }

        let queued_message_ids: Vec<String> = workspace
            .swarm_messages
            .iter()
            .filter(|message| message.swarm_id == run.id && message.delivery_state == "queued")
            .map(|message| message.id.clone())
            .collect();
        for message_id in queued_message_ids {
            let message = workspace
                .swarm_messages
                .iter()
                .find(|message| message.id == message_id)
                .cloned()
                .ok_or_else(|| "A queued message disappeared.".to_string())?;
            // Only the recipients that have not taken it yet: a pane that
            // already received the message is never typed into again, however
            // long another recipient stays busy or exited.
            let pending: Vec<String> = swarm::undelivered_recipients(&message)
                .into_iter()
                .map(str::to_string)
                .collect();
            let mut newly_delivered: Vec<String> = Vec::new();
            for recipient_id in &pending {
                let Some(recipient) = workspace
                    .swarm_agents
                    .iter()
                    .find(|agent| agent.id == *recipient_id && agent.swarm_id == run.id)
                    .cloned()
                else {
                    continue;
                };
                let Some(session_id) = recipient.runtime_session_id.as_deref() else {
                    continue;
                };
                if !swarm::ready_for_delivery(recipient.status) {
                    continue;
                }
                // A quiet pane takes a block cleanly, so quiet is still
                // preferred — but it can no longer be required. A CLI that is
                // working paints a spinner several times a second and never
                // goes quiet for 900ms, so every message addressed to a busy
                // agent waited until it finished, which for the whole of a
                // working run is never. That is why "tell builder-1 to stop
                // everything" sat in the queue: the pane it was for was busy,
                // which is exactly when a person sends that message. Past this
                // wait it goes into the composer, where a person typing to a
                // busy agent would put it.
                if !session_manager(app).output_settled(session_id, 900)
                    && store::now_millis().saturating_sub(message.created_at) < DELIVERY_PATIENCE_MS
                {
                    continue;
                }
                // The handle, so the recipient can reply to whoever sent this.
                // A line reading "From: Builder" names nothing the bus accepts
                // as a recipient, which is the difference between a reply and a
                // dead end; the role label stands in only for a pre-v2 record
                // that has no handle.
                let sender = message
                    .sender_agent_id
                    .as_deref()
                    .and_then(|id| workspace.swarm_agents.iter().find(|agent| agent.id == id))
                    .map(|agent| {
                        if agent.handle.is_empty() {
                            agent.role.label().to_string()
                        } else {
                            agent.handle.clone()
                        }
                    })
                    .unwrap_or_else(|| "User".to_string());
                // A FlagForge AI skill action is already a complete command.
                // Keep it unwrapped so `type_into_pane` can resolve it before
                // choosing the provider branch; ordinary squad messages keep
                // the readable envelope that gives the recipient context.
                let block = if message.content.trim_start().starts_with('/')
                    && !message.content.trim_start().starts_with("//")
                {
                    message.content.clone()
                } else {
                    format!(
                        "PROOFSWARM MESSAGE\nFrom: {sender}\nType: {:?}\nSubject: {}\n{}",
                        message.message_type, message.subject, message.content
                    )
                };
                // "Urgent" is documented to the squad as "stop what you are
                // doing and read this first", and until now that was a claim:
                // the block landed in the composer and was read whenever the
                // current turn happened to end. Escape is what both CLIs treat
                // as interrupt. Only ever sent to a pane that is ready or
                // working — a pane sitting on a prompt is never delivered to.
                if message.priority == swarm::MessagePriority::High {
                    let _ = session_manager(app).write_input(session_id, b"\x1b");
                    std::thread::sleep(std::time::Duration::from_millis(150));
                }
                // Same rule as the briefing above, and the reason this loop
                // collects rather than propagates: one unwritable pane used to
                // discard the record of every delivery already made in this
                // pass, so panes that had physically taken the message were
                // typed into again on the next poll, and again after that.
                if !type_into_pane(app, session_id, &recipient.runtime_id, &block) {
                    continue;
                }
                newly_delivered.push(recipient_id.clone());
            }
            if let Some(stored) = workspace
                .swarm_messages
                .iter_mut()
                .find(|message| message.id == message_id)
            {
                if !newly_delivered.is_empty() {
                    stored.delivered_recipient_ids.extend(newly_delivered);
                    changed = true;
                }
                if swarm::undelivered_recipients(stored).is_empty()
                    && stored.delivery_state != "delivered"
                {
                    stored.delivery_state = "delivered".to_string();
                    changed = true;
                }
            }
        }
        let now = store::now_millis();
        for message in workspace.swarm_messages.iter_mut().filter(|message| {
            message.swarm_id == run.id
                && message.priority == swarm::MessagePriority::High
                && message.acknowledged_at.is_none()
                && message.delivery_state == "delivered"
                && now.saturating_sub(message.created_at) >= 30_000
        }) {
            message.delivery_state = "escalated".to_string();
            changed = true;
        }

        let awaiting_ids: Vec<String> = workspace
            .swarm_tasks
            .iter()
            .filter(|task| {
                task.swarm_id == run.id
                    && task.status == swarm::SwarmTaskStatus::AwaitingVerification
            })
            .map(|task| task.id.clone())
            .collect();
        for task_id in awaiting_ids {
            // Only a proposal run ever has a task, so a task awaiting
            // verification without one is a corrupted record rather than a
            // squad, and is refused exactly as it was before squads existed.
            let proposal = proposal
                .as_ref()
                .ok_or_else(|| "The run's approved proposal is missing.".to_string())?;
            let root = worktree_for_task(workspace, &run, &task_id)
                .map(|record| PathBuf::from(&record.path))
                .unwrap_or_else(|| PathBuf::from(&project.canonical_path));
            let criteria_before = workspace.swarm_verification_criteria.len();
            create_swarm_criteria(workspace, &run, proposal, &task_id, &root)?;
            changed |= workspace.swarm_verification_criteria.len() != criteria_before;
            let pending = workspace
                .swarm_verification_criteria
                .iter()
                .find(|criterion| {
                    criterion.swarm_id == run.id
                        && criterion.task_id == task_id
                        && criterion.status == swarm::SwarmCriterionStatus::Pending
                })
                .cloned();
            if let Some(pending) = pending {
                let task = swarm::task_for(proposal, &task_id)?;
                let report = workspace
                    .swarm_completion_reports
                    .iter()
                    .find(|report| report.swarm_id == run.id && report.assignment_id == task_id);
                let commit = worktrees::head(&root).ok();
                let (status, summary, output) = if pending.criterion_type == "Diff review" {
                    inspect_swarm_diff(&root, &run.base_commit, task, report)
                } else if let Some(command) = pending.command.as_deref() {
                    let (status, summary, output) = verify::run_check(&root, command, 120_000);
                    (verification_status(status), summary, output)
                } else {
                    (
                        swarm::SwarmCriterionStatus::Unavailable,
                        "No trusted project command was detected.".to_string(),
                        String::new(),
                    )
                };
                if let Some(criterion) = workspace
                    .swarm_verification_criteria
                    .iter_mut()
                    .find(|criterion| criterion.id == pending.id)
                {
                    criterion.status = status;
                    criterion.summary = summary;
                    criterion.output = credentials::redact(&output)
                        .chars()
                        .take(64 * 1024)
                        .collect();
                    criterion.commit = commit;
                    criterion.run_number += 1;
                    criterion.finished_at = Some(store::now_millis());
                    changed = true;
                }
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter()
                    .find(|agent| agent.swarm_id == run.id && agent.task_id == task_id)
                {
                    let content = format!("{}: {:?}", pending.description, status);
                    let hash = swarm::stable_hash(&[&run.id, &pending.id, &content]);
                    workspace.swarm_messages.push(swarm::AgentMessage {
                        id: format!("msg_{}_{}", store::now_millis(), hash),
                        swarm_id: run.id.clone(),
                        sender_agent_id: None,
                        user_origin: false,
                        recipient_agent_ids: vec![agent.id.clone()],
                        message_type: swarm::AgentMessageType::VerificationResult,
                        subject: "Verification result".to_string(),
                        content,
                        related_task_ids: vec![task_id.clone()],
                        related_criterion_ids: vec![pending.id.clone()],
                        priority: if status == swarm::SwarmCriterionStatus::Passed {
                            swarm::MessagePriority::Normal
                        } else {
                            swarm::MessagePriority::High
                        },
                        created_at: store::now_millis(),
                        acknowledged_at: None,
                        version: pending.run_number + 1,
                        content_hash: hash,
                        hop_count: 0,
                        delivery_state: "queued".to_string(),
                        delivered_recipient_ids: Vec::new(),
                    });
                    changed = true;
                }
            }
            let criteria: Vec<_> = workspace
                .swarm_verification_criteria
                .iter()
                .filter(|criterion| criterion.swarm_id == run.id && criterion.task_id == task_id)
                .cloned()
                .collect();
            let all_passed = !criteria.is_empty()
                && criteria
                    .iter()
                    .filter(|criterion| criterion.required)
                    .all(|criterion| criterion.status == swarm::SwarmCriterionStatus::Passed);
            if all_passed {
                let commit = worktrees::head(&root)?;
                if let Some(task) = workspace
                    .swarm_tasks
                    .iter_mut()
                    .find(|task| task.swarm_id == run.id && task.id == task_id)
                {
                    task.verified_commit = Some(commit);
                    swarm::transition(
                        task,
                        swarm::SwarmTaskStatus::Verified,
                        "Every required criterion passed or was explicitly confirmed.",
                    )?;
                    changed = true;
                }
                if let Some(agent) = workspace
                    .swarm_agents
                    .iter_mut()
                    .find(|agent| agent.swarm_id == run.id && agent.task_id == task_id)
                {
                    swarm::set_agent_status(
                        agent,
                        swarm::SwarmAgentStatus::Verified,
                        store::now_millis(),
                    );
                    changed = true;
                }
            }
        }

        let mut run_tasks: Vec<_> = workspace
            .swarm_tasks
            .iter()
            .filter(|task| task.swarm_id == run.id)
            .cloned()
            .collect();
        swarm::unlock_verified_dependencies(&mut run_tasks);
        for unlocked in run_tasks
            .iter()
            .filter(|task| task.status == swarm::SwarmTaskStatus::Ready)
        {
            if let Some(stored) = workspace.swarm_tasks.iter_mut().find(|task| {
                task.swarm_id == run.id
                    && task.id == unlocked.id
                    && task.status == swarm::SwarmTaskStatus::Pending
            }) {
                *stored = unlocked.clone();
                changed = true;
            }
        }
        let all_verified = !run_tasks.is_empty()
            && run_tasks
                .iter()
                .all(|task| task.status == swarm::SwarmTaskStatus::Verified);
        let hard_blocked = run_tasks
            .iter()
            .any(|task| task.status == swarm::SwarmTaskStatus::Blocked)
            || workspace.swarm_agents.iter().any(|agent| {
                agent.swarm_id == run.id && agent.status == swarm::SwarmAgentStatus::Wedged
            });
        // A squad has no task graph, so none of the task-driven states below can
        // ever be reached: the run said "running" over five dead panes for the
        // rest of the session, beside a header honestly reporting that every
        // agent had finished. It also made the workspace one-shot, because the
        // guard against a second squad looks for a run that is not yet closed.
        let squad_agents = workspace
            .swarm_agents
            .iter()
            .filter(|agent| agent.swarm_id == run.id);
        let squad_over = squad
            && squad_agents.clone().next().is_some()
            && squad_agents.into_iter().all(|agent| {
                matches!(
                    agent.status,
                    swarm::SwarmAgentStatus::Exited
                        | swarm::SwarmAgentStatus::Failed
                        | swarm::SwarmAgentStatus::Stopped
                )
            });
        run.status = if squad_over {
            run.closed_at = Some(store::now_millis());
            swarm::SwarmRunStatus::Closed
        } else if hard_blocked {
            swarm::SwarmRunStatus::Blocked
        } else if all_verified {
            swarm::SwarmRunStatus::Verified
        } else if run_tasks
            .iter()
            .any(|task| task.status == swarm::SwarmTaskStatus::AwaitingVerification)
        {
            swarm::SwarmRunStatus::AwaitingVerification
        } else {
            swarm::SwarmRunStatus::Running
        };
        if let Some(stored) = workspace
            .swarm_runs
            .iter_mut()
            .find(|entry| entry.id == run.id)
        {
            // The heartbeat is read-mostly. A poll that discovered no change
            // keeps both the run timestamp and workspace file untouched.
            run.updated_at = stored.updated_at;
            if *stored != run {
                run.updated_at = store::now_millis();
                *stored = run;
                changed = true;
            }
        }

        // The transaction wrapper applies the same retention policy after the
        // closure returns. Applying it here as well lets this pass's dirty bit
        // describe the complete result, so a pruning-only pass still returns a
        // dashboard and a genuinely idle pass can return `None`.
        changed |= swarm::prune_message_history(&mut workspace.swarm_messages);

        let dashboard = if changed {
            Some(swarm_dashboard_from(
                app,
                workspace,
                workspace_configuration_id,
            )?)
        } else {
            None
        };
        Ok((dashboard, changed))
    })?;

    // The write has landed, so these can no longer be undone by a rollback that
    // is not going to happen. A failure to reach the session is reported as it
    // always was; the records and the panes now agree either way.
    for (session_id, enabled) in deferred_capture {
        // A session that ended between the decision and here is not a failure
        // of the advance pass: there is no capture left to switch. Aborting the
        // whole pass on it — and skipping every later pane's change — is how one
        // departed agent silenced a whole squad.
        let _ = session_manager(app).set_capture_enabled(&session_id, enabled, true);
    }
    Ok(advanced)
}

#[tauri::command]
async fn advance_swarm(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<Option<SwarmDashboard>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        advance_swarm_blocking(&app, &workspace_configuration_id)
    })
    .await
    .map_err(|error| format!("The swarm could not advance: {error}"))?
}

#[tauri::command]
fn send_swarm_message(
    app: AppHandle,
    workspace_configuration_id: String,
    recipient_agent_ids: Vec<String>,
    content: String,
    // The operator wants this read now, not at the end of whatever turn the
    // recipient is part-way through — delivery interrupts the pane for it.
    // Optional so a caller that predates the flag still compiles and sends a
    // normal message.
    urgent: Option<bool>,
) -> Result<SwarmDashboard, String> {
    let urgent = urgent.unwrap_or(false);
    with_workspace(&app, |workspace| {
        let run = current_swarm_run(workspace, &workspace_configuration_id)
            .ok_or_else(|| "Launch the swarm before sending a message.".to_string())?;
        let agents: Vec<_> = workspace
            .swarm_agents
            .iter()
            .filter(|agent| agent.swarm_id == run.id)
            .cloned()
            .collect();
        let tasks: Vec<_> = workspace
            .swarm_tasks
            .iter()
            .filter(|task| task.swarm_id == run.id)
            .cloned()
            .collect();
        let existing: Vec<_> = workspace
            .swarm_messages
            .iter()
            .filter(|message| message.swarm_id == run.id)
            .cloned()
            .collect();
        let message = swarm::make_message(
            &run.id,
            None,
            true,
            swarm::MessageEnvelope {
                recipient_agent_ids,
                message_type: swarm::AgentMessageType::CoordinatorDirective,
                subject: "Message from the user".to_string(),
                content,
                related_task_ids: Vec::new(),
                related_criterion_ids: Vec::new(),
                priority: Some(if urgent {
                    swarm::MessagePriority::High
                } else {
                    swarm::MessagePriority::Normal
                }),
                urgent,
                hop_count: 0,
            },
            &agents,
            &tasks,
            &existing,
        )?;
        workspace.swarm_messages.push(message);
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn acknowledge_swarm_message(
    app: AppHandle,
    workspace_configuration_id: String,
    message_id: String,
) -> Result<SwarmDashboard, String> {
    with_workspace(&app, |workspace| {
        let run = current_swarm_run(workspace, &workspace_configuration_id)
            .ok_or_else(|| "That swarm is not running.".to_string())?;
        let message = workspace
            .swarm_messages
            .iter_mut()
            .find(|message| message.id == message_id && message.swarm_id == run.id)
            .ok_or_else(|| "That message does not belong to this swarm.".to_string())?;
        if message.acknowledged_at.is_some() {
            return Err("That message was already acknowledged.".to_string());
        }
        message.acknowledged_at = Some(store::now_millis());
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn confirm_swarm_criterion(
    app: AppHandle,
    workspace_configuration_id: String,
    criterion_id: String,
    confirmed: bool,
    note: Option<String>,
) -> Result<SwarmDashboard, String> {
    with_workspace(&app, |workspace| {
        let run = current_swarm_run(workspace, &workspace_configuration_id)
            .ok_or_else(|| "That swarm is not running.".to_string())?;
        let criterion = workspace
            .swarm_verification_criteria
            .iter_mut()
            .find(|entry| entry.id == criterion_id && entry.swarm_id == run.id)
            .ok_or_else(|| "That criterion does not belong to this swarm.".to_string())?;
        if !matches!(
            criterion.status,
            swarm::SwarmCriterionStatus::RequiresUserConfirmation
                | swarm::SwarmCriterionStatus::Unavailable
        ) {
            return Err("That criterion is not waiting for a person.".to_string());
        }
        let note = note
            .map(|value| {
                credentials::redact(&value)
                    .chars()
                    .take(800)
                    .collect::<String>()
            })
            .filter(|value| !value.trim().is_empty());
        let evidence = format!("{}\n{}", criterion.description, criterion.output);
        criterion.status = if confirmed {
            swarm::SwarmCriterionStatus::Passed
        } else {
            swarm::SwarmCriterionStatus::Failed
        };
        criterion.summary = if confirmed {
            "Explicitly confirmed by the user.".to_string()
        } else {
            "Rejected by the user.".to_string()
        };
        criterion.finished_at = Some(store::now_millis());
        workspace
            .swarm_user_confirmations
            .push(swarm::SwarmUserConfirmation {
                id: format!("suc_{}", store::now_millis()),
                swarm_id: run.id,
                criterion_id,
                evidence_shown: credentials::redact(&evidence).chars().take(8_000).collect(),
                verdict: confirmed,
                note,
                created_at: store::now_millis(),
            });
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn retry_swarm_task(
    app: AppHandle,
    workspace_configuration_id: String,
    task_id: String,
) -> Result<SwarmDashboard, String> {
    with_workspace(&app, |workspace| {
        let run = current_swarm_run(workspace, &workspace_configuration_id)
            .ok_or_else(|| "That swarm is not running.".to_string())?;
        let agent = workspace
            .swarm_agents
            .iter()
            .find(|agent| agent.swarm_id == run.id && agent.task_id == task_id)
            .cloned()
            .ok_or_else(|| "That task has no agent.".to_string())?;
        let task = workspace
            .swarm_tasks
            .iter_mut()
            .find(|task| task.swarm_id == run.id && task.id == task_id)
            .ok_or_else(|| "That task does not belong to this swarm.".to_string())?;
        if !matches!(
            task.status,
            swarm::SwarmTaskStatus::AwaitingVerification | swarm::SwarmTaskStatus::Failed
        ) {
            return Err("That task is not waiting for a correction.".to_string());
        }
        if task.retry_count >= swarm::MAX_TASK_RETRIES {
            return Err("That task exhausted its bounded retries.".to_string());
        }
        let failed: Vec<String> = workspace
            .swarm_verification_criteria
            .iter()
            .filter(|criterion| {
                criterion.swarm_id == run.id
                    && criterion.task_id == task_id
                    && matches!(
                        criterion.status,
                        swarm::SwarmCriterionStatus::Failed
                            | swarm::SwarmCriterionStatus::Blocked
                            | swarm::SwarmCriterionStatus::Unavailable
                    )
            })
            .map(|criterion| format!("{}: {}", criterion.description, criterion.summary))
            .collect();
        if failed.is_empty() {
            return Err("A correction request needs a concrete failed criterion.".to_string());
        }
        task.retry_count += 1;
        task.prompt_version += 1;
        if task.status == swarm::SwarmTaskStatus::Failed {
            swarm::transition(
                task,
                swarm::SwarmTaskStatus::Ready,
                "The user requested a bounded retry.",
            )?;
            swarm::transition(
                task,
                swarm::SwarmTaskStatus::Assigned,
                "The correction stayed with the same isolated assignment.",
            )?;
            swarm::transition(
                task,
                swarm::SwarmTaskStatus::InProgress,
                "A cited correction was queued.",
            )?;
        } else {
            swarm::transition(
                task,
                swarm::SwarmTaskStatus::InProgress,
                "A cited correction was queued.",
            )?;
        }
        for criterion in workspace
            .swarm_verification_criteria
            .iter_mut()
            .filter(|criterion| {
                criterion.swarm_id == run.id && criterion.task_id == task_id && criterion.required
            })
        {
            criterion.required = false;
        }
        if let Some(stored) = workspace
            .swarm_agents
            .iter_mut()
            .find(|entry| entry.id == agent.id && entry.swarm_id == run.id)
        {
            stored.prompt_version = task.prompt_version;
            swarm::set_agent_status(
                stored,
                swarm::SwarmAgentStatus::Working,
                store::now_millis(),
            );
        }
        let content = format!(
            "Address these verified failures, commit the correction, and file a new completion report for prompt version {}:\n{}",
            task.prompt_version,
            failed.join("\n")
        );
        let hash = swarm::stable_hash(&[&run.id, &task_id, &content]);
        workspace.swarm_messages.push(swarm::AgentMessage {
            id: format!("msg_{}_{}", store::now_millis(), hash),
            swarm_id: run.id,
            sender_agent_id: None,
            user_origin: false,
            recipient_agent_ids: vec![agent.id],
            message_type: swarm::AgentMessageType::CorrectionRequest,
            subject: "Verification correction required".to_string(),
            content,
            related_task_ids: vec![task_id],
            related_criterion_ids: Vec::new(),
            priority: swarm::MessagePriority::High,
            created_at: store::now_millis(),
            acknowledged_at: None,
            version: task.prompt_version,
            content_hash: hash,
            hop_count: 0,
            delivery_state: "queued".to_string(),
            delivered_recipient_ids: Vec::new(),
        });
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn cancel_swarm_task(
    app: AppHandle,
    workspace_configuration_id: String,
    task_id: String,
) -> Result<SwarmDashboard, String> {
    let workspace = load_workspace(&app)?;
    let run = current_swarm_run(&workspace, &workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    let agent = workspace
        .swarm_agents
        .iter()
        .find(|agent| agent.swarm_id == run.id && agent.task_id == task_id)
        .cloned();
    if let Some(session_id) = agent
        .as_ref()
        .and_then(|agent| agent.runtime_session_id.as_deref())
    {
        session_manager(&app).stop_session(session_id, &session_events(&app))?;
    }
    with_workspace(&app, |workspace| {
        let task = workspace
            .swarm_tasks
            .iter_mut()
            .find(|task| task.swarm_id == run.id && task.id == task_id)
            .ok_or_else(|| "That task does not belong to this swarm.".to_string())?;
        swarm::transition(
            task,
            swarm::SwarmTaskStatus::Cancelled,
            "Cancelled by the user; worktree preserved.",
        )?;
        for downstream in workspace
            .swarm_tasks
            .iter_mut()
            .filter(|task| task.swarm_id == run.id && task.dependencies.contains(&task_id))
        {
            let _ = swarm::transition(
                downstream,
                swarm::SwarmTaskStatus::Blocked,
                "An upstream task was cancelled.",
            );
        }
        if let Some(agent) = workspace
            .swarm_agents
            .iter_mut()
            .find(|entry| entry.swarm_id == run.id && entry.task_id == task_id)
        {
            swarm::set_agent_status(agent, swarm::SwarmAgentStatus::Stopped, store::now_millis());
        }
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn resume_swarm_agent(
    app: AppHandle,
    workspace_configuration_id: String,
    agent_id: String,
) -> Result<SwarmDashboard, String> {
    let workspace = load_workspace(&app)?;
    let run = current_swarm_run(&workspace, &workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    let agent = workspace
        .swarm_agents
        .iter()
        .find(|agent| agent.id == agent_id && agent.swarm_id == run.id)
        .cloned()
        .ok_or_else(|| "That agent does not belong to this swarm.".to_string())?;
    if !matches!(
        agent.status,
        swarm::SwarmAgentStatus::NeedsLogin
            | swarm::SwarmAgentStatus::NeedsTrust
            | swarm::SwarmAgentStatus::NeedsPermission
    ) {
        return Err("That agent is not paused for user action.".to_string());
    }
    let session_id = agent
        .runtime_session_id
        .as_deref()
        .ok_or_else(|| "That agent has no live terminal.".to_string())?;
    let session_id = session_id.to_string();
    with_workspace(&app, |workspace| {
        let stored = workspace
            .swarm_agents
            .iter_mut()
            .find(|entry| entry.id == agent_id && entry.swarm_id == run.id)
            .ok_or_else(|| "That agent is no longer saved.".to_string())?;
        // Clearing the capture and resetting the cursor are one change, and an
        // advance pass holds this same lock while it reads capture and writes
        // the cursor. Done outside it, an advance could snapshot the buffer with
        // the trust prompt still in it, this could clear the buffer and zero the
        // cursor, and the advance would then persist the prompt as something the
        // agent said — the exact defect the gating exists to prevent.
        session_manager(&app).set_capture_enabled(&session_id, true, true)?;
        swarm::set_agent_status(
            stored,
            swarm::SwarmAgentStatus::Launching,
            store::now_millis(),
        );
        stored.output_cursor = 0;
        stored.last_activity_at = store::now_millis();
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

fn prepare_swarm_integration_blocking(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<(), String> {
    let workspace = load_workspace(app)?;
    let mut run = current_swarm_run(&workspace, workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    if run.status != swarm::SwarmRunStatus::Verified {
        return Err(
            "Every task must be verified at its exact commit before integration.".to_string(),
        );
    }
    if workspace
        .swarm_merges
        .iter()
        .any(|merge| merge.swarm_id == run.id && merge.status != swarm::MergeStatus::Abandoned)
    {
        return Err("This swarm already has an integration attempt.".to_string());
    }
    let proposal = workspace
        .swarm_proposals
        .iter()
        .find(|proposal| proposal.id == run.proposal_id && proposal.version == run.proposal_version)
        .cloned()
        .ok_or_else(|| "The approved proposal is missing.".to_string())?;
    let repo = swarm_repository(&workspace, &proposal)?;
    let root = swarm_worktree_root(app)?;
    let tasks: Vec<_> = workspace
        .swarm_tasks
        .iter()
        .filter(|task| task.swarm_id == run.id)
        .cloned()
        .collect();
    let order = swarm::topological_order(&tasks)?;
    for task in &tasks {
        if task.status != swarm::SwarmTaskStatus::Verified {
            return Err("An unverified task cannot enter integration.".to_string());
        }
        if let Some(record) = worktree_for_task(&workspace, &run, &task.id) {
            let current = worktrees::head(Path::new(&record.path))?;
            if task.verified_commit.as_deref() != Some(current.as_str()) {
                return Err(format!("“{}” changed after verification.", task.title));
            }
        }
    }
    let mut integration = worktrees::prepare_integration(
        &repo,
        &root,
        workspace_configuration_id,
        &run.id,
        &run.base_commit,
    )?;
    let now = store::now_millis();
    let mut merge = swarm::SwarmMergeRecord {
        id: format!("smg_{}", now),
        swarm_id: run.id.clone(),
        integration_worktree_id: integration.id.clone(),
        integration_branch: integration.branch.clone(),
        ordered_task_ids: order.clone(),
        merged_task_ids: Vec::new(),
        pre_target_commit: worktrees::head(&repo)?,
        integrated_commit: None,
        post_target_commit: None,
        integrated_diff: String::new(),
        verification_summary: Vec::new(),
        status: swarm::MergeStatus::Preparing,
        conflict_summary: None,
        created_at: now,
        approved_at: None,
    };
    for task_id in order {
        let Some(record) = worktree_for_task(&workspace, &run, &task_id) else {
            // Read-only tasks produce no branch and are represented in the
            // order, but there is nothing to merge.
            merge.merged_task_ids.push(task_id);
            continue;
        };
        if let Err(error) = worktrees::merge_branch(Path::new(&integration.path), &record.branch) {
            merge.status = swarm::MergeStatus::BlockedOnConflict;
            merge.conflict_summary = Some(credentials::redact(&error));
            break;
        }
        merge.merged_task_ids.push(task_id);
    }
    if merge.status == swarm::MergeStatus::Preparing {
        integration.head_commit = worktrees::head(Path::new(&integration.path))?;
        merge.integrated_commit = Some(integration.head_commit.clone());
        let context = context::build(
            Path::new(&integration.path),
            &run.original_request,
            &ContextLimits::default(),
        );
        let mut failures = Vec::new();
        for command in context
            .likely_build_commands
            .first()
            .into_iter()
            .chain(context.likely_test_commands.first())
        {
            let (status, summary, _) =
                verify::run_check(Path::new(&integration.path), command, 120_000);
            merge
                .verification_summary
                .push(format!("{command}: {summary}"));
            if status != verify::VerificationStatus::Passed {
                failures.push(format!("{command}: {summary}"));
            }
        }
        merge.integrated_diff = credentials::redact(&worktrees::diff_text(
            Path::new(&integration.path),
            &run.base_commit,
        )?);
        if failures.is_empty() {
            merge.status = swarm::MergeStatus::BlockedOnApproval;
            run.status = swarm::SwarmRunStatus::AwaitingMergeApproval;
        } else {
            merge.status = swarm::MergeStatus::BlockedOnPostMergeFailure;
            merge.conflict_summary = Some(failures.join("\n"));
            run.status = swarm::SwarmRunStatus::Blocked;
        }
    } else {
        run.status = swarm::SwarmRunStatus::Blocked;
    }
    run.updated_at = store::now_millis();
    with_workspace(app, |workspace| {
        workspace.swarm_worktrees.push(integration);
        workspace.swarm_merges.push(merge);
        if let Some(stored) = workspace
            .swarm_runs
            .iter_mut()
            .find(|entry| entry.id == run.id)
        {
            *stored = run;
        }
        Ok(())
    })
}

fn continue_swarm_integration_blocking(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<(), String> {
    let workspace = load_workspace(app)?;
    let mut run = current_swarm_run(&workspace, workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    let mut merge = workspace
        .swarm_merges
        .iter()
        .filter(|merge| merge.swarm_id == run.id)
        .max_by_key(|merge| merge.created_at)
        .cloned()
        .ok_or_else(|| "There is no integration attempt to continue.".to_string())?;
    if !matches!(
        merge.status,
        swarm::MergeStatus::BlockedOnConflict | swarm::MergeStatus::BlockedOnPostMergeFailure
    ) {
        return Err("That integration is not waiting for a committed resolution.".to_string());
    }
    let tasks: Vec<_> = workspace
        .swarm_tasks
        .iter()
        .filter(|task| task.swarm_id == run.id)
        .cloned()
        .collect();
    for task in &tasks {
        if task.status != swarm::SwarmTaskStatus::Verified {
            merge.status = swarm::MergeStatus::BlockedOnDeverifiedBranch;
            return Err("A task was de-verified while integration was paused.".to_string());
        }
        if let Some(record) = worktree_for_task(&workspace, &run, &task.id) {
            let current = worktrees::head(Path::new(&record.path))?;
            if task.verified_commit.as_deref() != Some(current.as_str()) {
                merge.status = swarm::MergeStatus::BlockedOnDeverifiedBranch;
                return Err(format!("“{}” changed after verification.", task.title));
            }
        }
    }
    let mut integration = workspace
        .swarm_worktrees
        .iter()
        .find(|record| record.id == merge.integration_worktree_id)
        .cloned()
        .ok_or_else(|| "The integration worktree is missing.".to_string())?;
    let integration_path = Path::new(&integration.path);
    if !worktrees::dirty_files(integration_path)?.is_empty() {
        return Err(
            "Resolve the integration conflict and commit it before continuing. ProofSwarm never commits a resolution for you."
                .to_string(),
        );
    }
    let order = swarm::topological_order(&tasks)?;
    if merge.status == swarm::MergeStatus::BlockedOnConflict {
        let conflicted_task = order
            .iter()
            .find(|task_id| !merge.merged_task_ids.contains(task_id))
            .cloned()
            .ok_or_else(|| "The recorded conflict has no remaining task.".to_string())?;
        if let Some(record) = worktree_for_task(&workspace, &run, &conflicted_task) {
            let integration_head = worktrees::head(integration_path)?;
            let branch_head = worktrees::head(Path::new(&record.path))?;
            if !worktrees::is_ancestor(integration_path, &branch_head, &integration_head)? {
                return Err(
                    "The conflict resolution commit does not contain the verified branch. Resolve and commit the merge before continuing."
                        .to_string(),
                );
            }
        }
        merge.merged_task_ids.push(conflicted_task);
    }
    merge.status = swarm::MergeStatus::Preparing;
    merge.conflict_summary = None;
    let remaining: Vec<_> = order
        .iter()
        .filter(|task_id| !merge.merged_task_ids.contains(task_id))
        .cloned()
        .collect();
    for task_id in remaining {
        let Some(record) = worktree_for_task(&workspace, &run, &task_id) else {
            merge.merged_task_ids.push(task_id);
            continue;
        };
        if let Err(error) = worktrees::merge_branch(integration_path, &record.branch) {
            merge.status = swarm::MergeStatus::BlockedOnConflict;
            merge.conflict_summary = Some(credentials::redact(&error));
            break;
        }
        merge.merged_task_ids.push(task_id);
    }
    if merge.status == swarm::MergeStatus::Preparing {
        integration.head_commit = worktrees::head(integration_path)?;
        merge.integrated_commit = Some(integration.head_commit.clone());
        merge.integrated_diff =
            credentials::redact(&worktrees::diff_text(integration_path, &run.base_commit)?);
        merge.verification_summary.clear();
        let context = context::build(
            integration_path,
            &run.original_request,
            &ContextLimits::default(),
        );
        let mut failures = Vec::new();
        for command in context
            .likely_build_commands
            .first()
            .into_iter()
            .chain(context.likely_test_commands.first())
        {
            let (status, summary, _) = verify::run_check(integration_path, command, 120_000);
            merge
                .verification_summary
                .push(format!("{command}: {summary}"));
            if status != verify::VerificationStatus::Passed {
                failures.push(format!("{command}: {summary}"));
            }
        }
        if failures.is_empty() {
            merge.status = swarm::MergeStatus::BlockedOnApproval;
            run.status = swarm::SwarmRunStatus::AwaitingMergeApproval;
        } else {
            merge.status = swarm::MergeStatus::BlockedOnPostMergeFailure;
            merge.conflict_summary = Some(failures.join("\n"));
            run.status = swarm::SwarmRunStatus::Blocked;
        }
    } else {
        run.status = swarm::SwarmRunStatus::Blocked;
    }
    run.updated_at = store::now_millis();
    with_workspace(app, |workspace| {
        if let Some(stored) = workspace
            .swarm_worktrees
            .iter_mut()
            .find(|record| record.id == integration.id)
        {
            *stored = integration;
        }
        if let Some(stored) = workspace
            .swarm_merges
            .iter_mut()
            .find(|record| record.id == merge.id)
        {
            *stored = merge;
        }
        if let Some(stored) = workspace
            .swarm_runs
            .iter_mut()
            .find(|record| record.id == run.id)
        {
            *stored = run;
        }
        Ok(())
    })
}

#[tauri::command]
async fn prepare_swarm_integration(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    let integration_app = app.clone();
    let integration_workspace = workspace_configuration_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        prepare_swarm_integration_blocking(&integration_app, &integration_workspace)
    })
    .await
    .map_err(|error| format!("Integration could not be prepared: {error}"))??;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
async fn continue_swarm_integration(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    let integration_app = app.clone();
    let integration_workspace = workspace_configuration_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        continue_swarm_integration_blocking(&integration_app, &integration_workspace)
    })
    .await
    .map_err(|error| format!("Integration could not continue: {error}"))??;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn approve_swarm_merge(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    let workspace = load_workspace(&app)?;
    let mut run = current_swarm_run(&workspace, &workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    let mut merge = workspace
        .swarm_merges
        .iter()
        .filter(|merge| merge.swarm_id == run.id)
        .max_by_key(|merge| merge.created_at)
        .cloned()
        .ok_or_else(|| "Prepare integration first.".to_string())?;
    if merge.status != swarm::MergeStatus::BlockedOnApproval {
        return Err("Integration is not eligible for final approval.".to_string());
    }
    let proposal = workspace
        .swarm_proposals
        .iter()
        .find(|proposal| proposal.id == run.proposal_id && proposal.version == run.proposal_version)
        .cloned()
        .ok_or_else(|| "The approved proposal is missing.".to_string())?;
    let repo = swarm_repository(&workspace, &proposal)?;
    if worktrees::head(&repo)? != merge.pre_target_commit {
        return Err("The target branch moved after integration was prepared.".to_string());
    }
    worktrees::merge_integration_to_target(&repo, &merge.integration_branch)?;
    merge.post_target_commit = Some(worktrees::head(&repo)?);
    merge.status = swarm::MergeStatus::Merged;
    merge.approved_at = Some(store::now_millis());
    run.status = swarm::SwarmRunStatus::Integrating;
    run.updated_at = store::now_millis();
    with_workspace(&app, |workspace| {
        if let Some(stored) = workspace
            .swarm_merges
            .iter_mut()
            .find(|entry| entry.id == merge.id)
        {
            *stored = merge;
        }
        if let Some(stored) = workspace
            .swarm_runs
            .iter_mut()
            .find(|entry| entry.id == run.id)
        {
            *stored = run;
        }
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn rollback_swarm_merge(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    let workspace = load_workspace(&app)?;
    let run = current_swarm_run(&workspace, &workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    let mut merge = workspace
        .swarm_merges
        .iter()
        .filter(|merge| merge.swarm_id == run.id)
        .max_by_key(|merge| merge.created_at)
        .cloned()
        .ok_or_else(|| "There is no integration to roll back.".to_string())?;
    if merge.status != swarm::MergeStatus::Merged {
        return Err("Only an applied integration can be rolled back.".to_string());
    }
    let post = merge
        .post_target_commit
        .as_deref()
        .ok_or_else(|| "The integrated target commit is missing.".to_string())?;
    let proposal = workspace
        .swarm_proposals
        .iter()
        .find(|proposal| proposal.id == run.proposal_id && proposal.version == run.proposal_version)
        .cloned()
        .ok_or_else(|| "The approved proposal is missing.".to_string())?;
    let repo = swarm_repository(&workspace, &proposal)?;
    worktrees::revert_integration(&repo, &merge.pre_target_commit, post)?;
    merge.status = swarm::MergeStatus::RolledBack;
    with_workspace(&app, |workspace| {
        if let Some(stored) = workspace
            .swarm_merges
            .iter_mut()
            .find(|entry| entry.id == merge.id)
        {
            *stored = merge;
        }
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

#[tauri::command]
fn abandon_swarm_integration(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    with_workspace(&app, |workspace| {
        let run = current_swarm_run(workspace, &workspace_configuration_id)
            .ok_or_else(|| "That swarm is not running.".to_string())?;
        let merge = workspace
            .swarm_merges
            .iter_mut()
            .filter(|merge| merge.swarm_id == run.id)
            .max_by_key(|merge| merge.created_at)
            .ok_or_else(|| "There is no integration attempt to abandon.".to_string())?;
        merge.status = swarm::MergeStatus::Abandoned;
        Ok(())
    })?;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

fn export_swarm_proof_blocking(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<(), String> {
    let workspace = load_workspace(app)?;
    let mut run = current_swarm_run(&workspace, workspace_configuration_id)
        .ok_or_else(|| "That swarm is not running.".to_string())?;
    let merge = workspace
        .swarm_merges
        .iter()
        .filter(|merge| merge.swarm_id == run.id)
        .max_by_key(|merge| merge.created_at)
        .cloned()
        .ok_or_else(|| "Finish or abandon integration before exporting proof.".to_string())?;
    if !matches!(
        merge.status,
        swarm::MergeStatus::Merged | swarm::MergeStatus::Abandoned | swarm::MergeStatus::RolledBack
    ) {
        return Err("Integration is not in a terminal state.".to_string());
    }
    let tasks: Vec<_> = workspace
        .swarm_tasks
        .iter()
        .filter(|entry| entry.swarm_id == run.id)
        .cloned()
        .collect();
    if tasks.iter().any(|task| {
        !matches!(
            task.status,
            swarm::SwarmTaskStatus::Verified
                | swarm::SwarmTaskStatus::Failed
                | swarm::SwarmTaskStatus::Cancelled
                | swarm::SwarmTaskStatus::Blocked
        )
    }) {
        return Err(
            "Every task must be in a terminal state before the proof package is assembled."
                .to_string(),
        );
    }
    let folder = app_data_file(app, &format!("proofswarm/proofs/{}", run.id))?;
    fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not create the proof package: {error}"))?;
    let proposal = workspace
        .swarm_proposals
        .iter()
        .find(|entry| entry.id == run.proposal_id)
        .cloned();
    let branch_diffs: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| {
            entry.workspace_configuration_id == workspace_configuration_id
                && entry.task_id != "__integration__"
        })
        .map(|entry| {
            let diff = worktrees::diff_text(Path::new(&entry.path), &entry.base_commit)
                .unwrap_or_else(|error| format!("Diff unavailable: {error}"));
            serde_json::json!({
                "taskId": entry.task_id,
                "branch": entry.branch,
                "baseCommit": entry.base_commit,
                "headCommit": worktrees::head(Path::new(&entry.path)).unwrap_or_else(|_| entry.head_commit.clone()),
                "diff": diff,
            })
        })
        .collect();
    let data = serde_json::json!({
        "run": run,
        "originalRequest": run.original_request,
        "proposal": proposal,
        "priorProposalVersions": workspace.swarm_proposals.iter().filter(|entry| entry.workspace_configuration_id == workspace_configuration_id).collect::<Vec<_>>(),
        "clarifications": workspace.manager_clarifications.iter().filter(|entry| entry.request_id == run.manager_request_id).collect::<Vec<_>>(),
        "tasks": tasks,
        "agents": workspace.swarm_agents.iter().filter(|entry| entry.swarm_id == run.id).collect::<Vec<_>>(),
        "messages": workspace.swarm_messages.iter().filter(|entry| entry.swarm_id == run.id).collect::<Vec<_>>(),
        "completionReports": workspace.swarm_completion_reports.iter().filter(|entry| entry.swarm_id == run.id).collect::<Vec<_>>(),
        "verification": workspace.swarm_verification_criteria.iter().filter(|entry| entry.swarm_id == run.id).collect::<Vec<_>>(),
        "confirmations": workspace.swarm_user_confirmations.iter().filter(|entry| entry.swarm_id == run.id).collect::<Vec<_>>(),
        "worktrees": workspace.swarm_worktrees.iter().filter(|entry| entry.workspace_configuration_id == workspace_configuration_id).collect::<Vec<_>>(),
        "branchDiffs": branch_diffs,
        "finalIntegratedDiff": merge.integrated_diff,
        "merge": merge,
        "auditEvents": workspace.manager_events.iter().filter(|entry| entry.manager_request_id == run.manager_request_id).collect::<Vec<_>>(),
    });
    let raw = serde_json::to_string_pretty(&data)
        .map_err(|error| format!("Could not serialize the proof package: {error}"))?;
    let redacted_value = credentials::redact_json(data);
    let redacted = serde_json::to_string_pretty(&redacted_value)
        .map_err(|error| format!("Could not redact the proof package: {error}"))?;
    let redaction_log = if raw == redacted {
        Vec::new()
    } else {
        vec!["Final export pass replaced secret-shaped text.".to_string()]
    };
    let data_file = folder.join("proof.json");
    fs::write(&data_file, redacted)
        .map_err(|error| format!("Could not write proof.json: {error}"))?;
    let verified = tasks
        .iter()
        .filter(|task| task.status == swarm::SwarmTaskStatus::Verified)
        .count();
    let summary = format!(
        "# ProofSwarm proof package\n\nOriginal request:\n\n{}\n\n## Result\n\n- Verified tasks: {verified}/{}\n- Integration: {:?}\n- Credential-bearing login streams were not persisted.\n- Full append-only evidence, prompts, messages, branch diffs, checks, confirmations, and merge records: `proof.json`\n\n## Rollback\n\nProofSwarm records target {} before integration and {} after integration. Rollback creates an additive revert commit only while the target still equals the recorded post-integration commit; it never rewrites history.\n",
        credentials::redact(&run.original_request),
        tasks.len(),
        merge.status,
        merge.pre_target_commit,
        merge.post_target_commit.as_deref().unwrap_or("not merged"),
    );
    let summary_file = folder.join("README.md");
    fs::write(&summary_file, summary)
        .map_err(|error| format!("Could not write the proof summary: {error}"))?;
    let package = swarm::ProofPackageRecord {
        id: store::unique_id("spk"),
        swarm_id: run.id.clone(),
        folder: folder.to_string_lossy().into_owned(),
        summary_file: summary_file.to_string_lossy().into_owned(),
        data_file: data_file.to_string_lossy().into_owned(),
        redaction_log,
        created_at: store::now_millis(),
    };
    run.status = swarm::SwarmRunStatus::Closed;
    run.closed_at = Some(store::now_millis());
    run.updated_at = store::now_millis();
    with_workspace(app, |workspace| {
        workspace.swarm_proof_packages.push(package);
        if let Some(stored) = workspace
            .swarm_runs
            .iter_mut()
            .find(|entry| entry.id == run.id)
        {
            *stored = run;
        }
        Ok(())
    })
}

#[tauri::command]
async fn export_swarm_proof(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<SwarmDashboard, String> {
    let export_app = app.clone();
    let export_workspace = workspace_configuration_id.clone();
    tauri::async_runtime::spawn_blocking(move || {
        export_swarm_proof_blocking(&export_app, &export_workspace)
    })
    .await
    .map_err(|error| format!("The proof package could not be exported: {error}"))??;
    swarm_dashboard_snapshot(&app, &workspace_configuration_id)
}

/// One answer to one question the Manager asked.
///
/// The renderer names a question id and picks from that question's own options.
/// It cannot invent an id, answer a question belonging to another workspace, or
/// supply an option that was never offered — all three are checked here rather
/// than trusted, because an answer is what unlocks a destructive plan.
#[tauri::command]
async fn answer_clarification(
    app: AppHandle,
    workspace_configuration_id: String,
    question_id: String,
    selected_option_ids: Vec<String>,
    custom_answer: Option<String>,
) -> Result<ConversationView, String> {
    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;
    let workspace = load_workspace(&app)?;

    let stored = workspace
        .manager_clarifications
        .iter()
        .find(|entry| entry.id == question_id)
        .cloned()
        .ok_or_else(|| "That question is not one FlagForge AI asked.".to_string())?;

    // Ownership by identity, not by what the renderer claimed.
    if stored.conversation_id != conversation.id {
        return Err("That question belongs to a different conversation.".to_string());
    }
    if conversation.active_request_id.as_deref() != Some(stored.request_id.as_str()) {
        return Err("That question belongs to a request that is no longer active.".to_string());
    }
    if stored.is_answered() {
        return Err("That question has already been answered.".to_string());
    }

    // Only options the question itself offered.
    let mut selected: Vec<String> = Vec::new();
    for id in selected_option_ids.iter().take(16) {
        if !stored.options.iter().any(|option| &option.id == id) {
            return Err("That is not one of the answers offered.".to_string());
        }
        if !selected.contains(id) {
            selected.push(id.clone());
        }
    }
    if stored.question_type == refine::QuestionType::SingleChoice && selected.len() > 1 {
        return Err("Only one answer may be chosen for that question.".to_string());
    }

    // Free text crosses the same boundary every user message does.
    let custom = custom_answer
        .map(|text| text.chars().take(2_000).collect::<String>())
        .map(|text| conversation::scrub_secrets(&text))
        .filter(|(text, _)| !text.trim().is_empty());
    let redacted = custom.as_ref().is_some_and(|(_, redacted)| *redacted);
    let custom = custom.map(|(text, _)| text);

    if selected.is_empty() && custom.is_none() {
        return Err("Choose an answer, or write one.".to_string());
    }
    if !stored.allow_custom_answer && custom.is_some() {
        return Err("That question does not take a written answer.".to_string());
    }

    let mut answered = stored.clone();
    answered.selected_option_ids = selected;
    answered.custom_answer = custom;
    answered.answered_at = Some(store::now_millis());
    let shown = answered.answer_text().unwrap_or_default();

    let request_id = answered.request_id.clone();
    let saved = answered.clone();
    with_workspace(&app, |workspace| {
        workspace
            .manager_clarifications
            .retain(|entry| entry.id != saved.id);
        workspace.manager_clarifications.push(saved.clone());
        Ok(())
    })?;

    // The answer reads as the user's own turn, because it is one.
    let mut messages = vec![conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::User,
        conversation::ConversationMessageType::ClarificationAnswer,
        format!("{}\n{shown}", answered.question),
        0,
    )];
    if redacted {
        messages.push(conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::System,
            conversation::ConversationMessageType::Warning,
            "Something in that answer looked like a credential, so FlagForge AI replaced it before storing it.",
            1,
        ));
    }

    // Re-plan with the answer in hand: the same conversation, the same request,
    // a better proposal.
    let replanned = rebuild_plan(&app, &request_id).await;
    match replanned {
        Ok(proposal) => {
            let total = configuration_for(&load_workspace(&app)?, &workspace_configuration_id)
                .map(|configuration| configuration.terminals.len())
                .unwrap_or(0);
            conversation.active_request_id = Some(proposal.request.id.clone());
            messages.push(conversation::message(
                &conversation.id,
                Some(&proposal.request.id),
                conversation::MessageAuthor::Manager,
                conversation::ConversationMessageType::ProposalRevision,
                "Thanks — I revised the plan with that.",
                messages.len(),
            ));
            messages.push(conversation::message(
                &conversation.id,
                Some(&proposal.request.id),
                conversation::MessageAuthor::Manager,
                conversation::ConversationMessageType::ManagerSummary,
                proposal_summary(&proposal, total),
                messages.len(),
            ));
            if !blocking_questions_open(&load_workspace(&app)?, &proposal.request.id) {
                messages.push(conversation::message(
                    &conversation.id,
                    Some(&proposal.request.id),
                    conversation::MessageAuthor::Manager,
                    conversation::ConversationMessageType::Proposal,
                    plan_message(&app, &proposal),
                    messages.len(),
                ));
            }
        }
        Err(reason) => messages.push(conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::System,
            conversation::ConversationMessageType::Failure,
            reason,
            messages.len(),
        )),
    }

    save_conversation(&app, &conversation, messages)?;
    conversation_view(&app, &workspace_configuration_id).await
}

/// Records a person's own judgement on one manual acceptance criterion.
///
/// Some criteria cannot be checked by running anything — "the button looks
/// right" is decided by a person looking at it. Without this the work sits at
/// `awaitingUserConfirmation` forever, so a visual task can never legitimately
/// complete.
///
/// The renderer names a criterion id it was shown and nothing else. Everything
/// that makes the answer safe is checked here: that the row exists, that it
/// belongs to this conversation's own live request, that its assignment is
/// really in that request's plan, that it is a manual check rather than a
/// command FlagForge AI ran, and that it has not already been decided. One
/// confirmation settles exactly one criterion — never the rest.
#[tauri::command]
async fn confirm_verification_criterion(
    app: AppHandle,
    workspace_configuration_id: String,
    criterion_id: String,
    confirmed: bool,
    note: Option<String>,
) -> Result<ConversationView, String> {
    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;
    let workspace = load_workspace(&app)?;

    let row = workspace
        .verification_results
        .iter()
        .find(|entry| entry.criterion_id == criterion_id)
        .cloned()
        .ok_or_else(|| "That is not a check FlagForge AI is waiting on.".to_string())?;

    // Ownership by identity, never by what the renderer claimed. Every reason
    // this id might not be theirs to answer lives in one testable function.
    let request_id = conversation.active_request_id.clone().unwrap_or_default();
    let plan = load_plan(&workspace, &request_id).ok();
    let task = plan.as_ref().and_then(|(_, graph)| {
        graph
            .tasks
            .iter()
            .find(|task| task.id == row.assignment_id)
            .cloned()
    });
    if let Some(reason) = verify::confirmation_block(&verify::ConfirmationContext {
        row: Some(&row),
        active_request_id: conversation.active_request_id.as_deref(),
        workspace_configuration_id: &workspace_configuration_id,
        request_workspace_configuration_id: plan
            .as_ref()
            .map(|(request, _)| request.workspace_configuration_id.as_str()),
        assignment_in_plan: task.is_some(),
    }) {
        return Err(reason);
    }
    let task =
        task.ok_or_else(|| "That check's assignment is not part of this plan.".to_string())?;

    // Free text crosses the same boundary every user message does.
    let note = note
        .map(|text| text.chars().take(400).collect::<String>())
        .map(|text| conversation::scrub_secrets(&text))
        .filter(|(text, _)| !text.trim().is_empty())
        .map(|(text, _)| text);

    let decided = criterion_id.clone();
    let outcome = if confirmed {
        verify::VerificationStatus::Passed
    } else {
        verify::VerificationStatus::Failed
    };
    let summary = if confirmed {
        format!("You confirmed this yourself: {}", row.command)
    } else {
        format!("You rejected this: {}", row.command)
    };
    let stored_note = note.clone();
    with_workspace(&app, |workspace| {
        let Some(entry) = workspace
            .verification_results
            .iter_mut()
            .find(|entry| entry.criterion_id == decided)
        else {
            return Err("That check is no longer saved.".to_string());
        };
        entry.status = outcome;
        entry.source = verify::VerificationSource::User;
        entry.summary = summary.clone();
        entry.note = stored_note.clone();
        entry.finished_at = Some(store::now_millis());
        workspace.manager_events.push(manager::event(
            &request_id,
            Some(&entry.assignment_id),
            manager::ManagerEventType::PromptQualityChecked,
            format!(
                "You {} a manual criterion: {}",
                if confirmed { "confirmed" } else { "rejected" },
                entry.command
            ),
            0,
        ));
        Ok(())
    })?;

    let messages = vec![conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::User,
        conversation::ConversationMessageType::ClarificationAnswer,
        format!(
            "{} for \u{201c}{}\u{201d}: {}{}",
            if confirmed { "Confirmed" } else { "Rejected" },
            task.title,
            row.command,
            note.map(|note| format!("\n{note}")).unwrap_or_default()
        ),
        0,
    )];
    save_conversation(&app, &conversation, messages)?;

    // A rejection is a failed criterion, so the plan is no longer finished:
    // the closing report is rewritten from what is true now.
    conversation.status = conversation::ConversationStatus::Running;
    conversation_view(&app, &workspace_configuration_id).await
}

/// Re-plans one existing request in place, with whatever has been answered
/// since. The request keeps its id, so the conversation keeps its thread.
async fn rebuild_plan(
    app: &AppHandle,
    request_id: &str,
) -> Result<manager::ManagerProposal, String> {
    let workspace = load_workspace(app)?;
    let (request, _) = load_plan(&workspace, request_id)?;
    let configuration = configuration_for(&workspace, &request.workspace_configuration_id)?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;

    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(&root, &request.user_request, &ContextLimits::default());
    let classification = classify::classify(&request.user_request, &context);
    let capacity = capacity_now(app, &configuration);
    let refinement = refine_for(&workspace, &request, &classification, &context);
    let proposal = manager::propose(
        &request,
        &classification,
        &refinement,
        &context,
        &configuration,
        &capacity,
        &manager::RoutingPolicy::default(),
        classify::estimate_context_size(&request.user_request, &context),
    );

    let saved = proposal.clone();
    let asked = refinement.clarification_questions.clone();
    with_workspace(app, |workspace| {
        store_graph(workspace, saved.graph.clone());
        for question in &asked {
            if !workspace
                .manager_clarifications
                .iter()
                .any(|entry| entry.id == question.id)
            {
                workspace.manager_clarifications.push(question.clone());
            }
        }
        Ok(())
    })?;
    Ok(proposal)
}

/// Stores the advanced settings. Nothing here starts or sends anything.
#[tauri::command]
fn update_conversation_settings(
    app: AppHandle,
    workspace_configuration_id: String,
    settings: ConversationSettingsInput,
) -> Result<conversation::ManagerConversation, String> {
    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;
    conversation.selected_manager_runtime = settings.intelligence;
    conversation.selected_manager_model_preference = settings.model_preference;
    conversation.selected_quality_preference = settings.quality_preference;
    conversation.autonomy_mode = settings.autonomy_mode;
    conversation.maximum_agents = settings.maximum_agents.filter(|count| *count > 0);

    // Protected paths are constraints like any other, and are kept in the same
    // list so a path typed in settings survives summarisation too.
    conversation
        .active_constraints
        .retain(|entry| !entry.starts_with("Do not change "));
    for path in settings.protected_paths.iter().take(24) {
        let path = path.trim();
        if !path.is_empty() && path.len() <= 200 {
            conversation
                .active_constraints
                .push(format!("Do not change {path}."));
        }
    }

    conversation.updated_at = store::now_millis();
    let stored = conversation.clone();
    with_workspace(&app, |workspace| {
        workspace
            .manager_conversations
            .retain(|entry| entry.id != stored.id);
        workspace.manager_conversations.push(stored.clone());
        Ok(())
    })?;
    Ok(conversation)
}

/// Stops whatever the Manager is doing. Never claims work was undone.
#[tauri::command]
async fn stop_manager_conversation(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<ConversationView, String> {
    let mut conversation = load_or_open_conversation(&app, &workspace_configuration_id)?;
    let Some(request_id) = conversation.active_request_id.clone() else {
        return conversation_view(&app, &workspace_configuration_id).await;
    };

    cancel_manager_brain(app.clone(), request_id.clone())
        .await
        .ok();
    cancel_manager_request(app.clone(), request_id.clone())?;

    conversation.status = conversation::ConversationStatus::Idle;
    conversation.active_request_id = None;
    let messages = vec![conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::System,
        conversation::ConversationMessageType::Warning,
        "Stopped. Nothing further will be sent. Sessions already running were not stopped and no change any agent made was undone — stop those from the Terminals tab if you want them ended.",
        0,
    )];
    save_conversation(&app, &conversation, messages)?;
    conversation_view(&app, &workspace_configuration_id).await
}

/// The conversation, refreshed — and, inside an approved plan, pushed along.
#[tauri::command]
async fn manager_conversation(
    app: AppHandle,
    workspace_configuration_id: String,
) -> Result<ConversationView, String> {
    load_or_open_conversation(&app, &workspace_configuration_id)?;
    conversation_view(&app, &workspace_configuration_id).await
}

/// Reads everything the screen shows, advancing the Manager session and the
/// dispatcher on the way.
async fn conversation_view(
    app: &AppHandle,
    workspace_configuration_id: &str,
) -> Result<ConversationView, String> {
    let mut conversation = load_or_open_conversation(app, workspace_configuration_id)?;
    let configuration = configuration_for(&load_workspace(app)?, workspace_configuration_id)?;
    let planning_only = configuration.product_mode == workspaces::ProductMode::ProofSwarm;

    // The Manager's own session first: its answer is what the plan comes from.
    let brain = match conversation.active_request_id.as_deref() {
        Some(request_id) => manager_brain_state(app.clone(), request_id.to_string()).ok(),
        None => None,
    };

    let mut new_messages = narrate_brain(app, &mut conversation, brain.as_ref())?;
    if !planning_only {
        new_messages.extend(pump_dispatch(app, &mut conversation, new_messages.len()).await?);
        new_messages.extend(pump_execution(app, &mut conversation, new_messages.len()).await?);
    }

    // Only this conversation's own request is shown. A plan made before the
    // conversation existed — or by a request the user cancelled — is not
    // something this screen may present as "ready for your approval".
    let mut state = manager_state(app.clone(), workspace_configuration_id.to_string())?;
    if state.request.as_ref().map(|request| request.id.as_str())
        != conversation.active_request_id.as_deref()
    {
        state = ManagerState {
            request: None,
            graph: None,
            dispatches: Vec::new(),
            events: Vec::new(),
            capacity: state.capacity,
            dispatch_status: Default::default(),
            blocked_reasons: Default::default(),
            reports: Default::default(),
            verifications: Default::default(),
        };
    }

    // The goal is only passed while there is nothing planned yet, because that
    // is the only time the tier estimate is what the screen shows. Once a
    // Manager session exists its own recorded model is the truth, and reading
    // the whole project again every two seconds to re-estimate would be a
    // filesystem walk per poll for an answer nobody is looking at.
    let options = manager_brain_options(
        app.clone(),
        workspace_configuration_id.to_string(),
        if brain.is_some() {
            String::new()
        } else {
            conversation.current_goal.clone()
        },
        conversation.selected_manager_runtime,
        conversation.selected_manager_model_preference,
    )?;

    // Status is read from what is really true, never from what was hoped for.
    conversation.status = match state.request.as_ref().map(|request| request.status) {
        Some(manager::ManagerRequestStatus::Proposed) => {
            conversation::ConversationStatus::AwaitingApproval
        }
        Some(manager::ManagerRequestStatus::Analyzing) => {
            conversation::ConversationStatus::Planning
        }
        Some(manager::ManagerRequestStatus::Approved) if planning_only => {
            conversation::ConversationStatus::Approved
        }
        Some(manager::ManagerRequestStatus::Approved)
        | Some(manager::ManagerRequestStatus::Dispatching)
        | Some(manager::ManagerRequestStatus::Running) => conversation::ConversationStatus::Running,
        Some(manager::ManagerRequestStatus::Cancelled) => conversation::ConversationStatus::Idle,
        // Nothing of this conversation's own is in flight. Whatever the status
        // was last time, it is not "ready for your approval" now.
        None => conversation::ConversationStatus::Idle,
        _ => conversation.status,
    };
    if brain
        .as_ref()
        .and_then(|view| view.session.as_ref())
        .is_some_and(|session| {
            matches!(
                session.status,
                brain::ManagerBrainSessionStatus::AuthenticationRequired
                    | brain::ManagerBrainSessionStatus::NeedsUserInput
                    | brain::ManagerBrainSessionStatus::UsageLimitReached
            )
        })
    {
        conversation.status = conversation::ConversationStatus::NeedsUser;
    }

    let stored = load_workspace(app)?;
    let all = conversation_messages(&stored, &conversation.id);
    let assignments: Vec<String> = state
        .graph
        .as_ref()
        .map(|graph| graph.tasks.iter().map(|task| task.id.clone()).collect())
        .unwrap_or_default();
    conversation.summary = conversation::summarize(
        &conversation.summary,
        &all,
        &conversation.current_goal,
        &conversation.active_constraints,
        &assignments,
    );

    save_conversation(app, &conversation, new_messages)?;
    let stored = load_workspace(app)?;
    let all = conversation_messages(&stored, &conversation.id);
    let messages = conversation::recent_messages(&all).to_vec();

    let manager_runtime = brain
        .as_ref()
        .and_then(|view| view.session.as_ref())
        .map(|session| session.runtime_id.clone())
        .or_else(|| options.choice.runtime_id.clone())
        .unwrap_or_else(|| runtime::RUNTIME_CLAUDE_CODE.to_string());
    let manager_model = models::model_confirmation(
        &manager_runtime,
        brain
            .as_ref()
            .and_then(|view| view.session.as_ref())
            .and_then(|session| session.requested_model_recommendation.as_deref())
            .or(options.recommended_model_id.as_deref()),
        brain
            .as_ref()
            .and_then(|view| view.session.as_ref())
            .and_then(|session| session.confirmed_launch_model.as_deref()),
    );

    let conversation_active = conversation_for(&stored, workspace_configuration_id)
        .and_then(|entry| entry.active_request_id);
    let working = brain
        .as_ref()
        .and_then(|view| view.session.as_ref())
        .is_some_and(|session| !session.status.is_settled());

    // Computed before `state` is moved into the view.
    let allocation = if planning_only {
        None
    } else {
        allocation_preview(app, &stored, &state)
    };
    let swarm_proposal = if planning_only {
        stored
            .swarm_proposals
            .iter()
            .filter(|entry| {
                entry.workspace_configuration_id == workspace_configuration_id
                    && Some(entry.manager_request_id.as_str()) == conversation_active.as_deref()
            })
            .max_by_key(|entry| entry.version)
            .cloned()
    } else {
        None
    };

    Ok(ConversationView {
        conversation: conversation_for(&stored, workspace_configuration_id).unwrap_or(conversation),
        messages,
        brain,
        state,
        options,
        manager_model,
        allocation,
        swarm_proposal,
        clarifications: stored
            .manager_clarifications
            .iter()
            .filter(|entry| Some(entry.request_id.as_str()) == conversation_active.as_deref())
            .cloned()
            .collect(),
        working,
    })
}

/// Turns the Manager session's state into messages, once each.
///
/// Validated output only: nothing here reads the CLI's terminal stream, so no
/// raw output and nothing a model was thinking can reach the timeline.
fn narrate_brain(
    app: &AppHandle,
    conversation: &mut conversation::ManagerConversation,
    brain: Option<&brain::ManagerBrainView>,
) -> Result<Vec<conversation::ManagerConversationMessage>, String> {
    let Some(view) = brain else {
        return Ok(Vec::new());
    };
    let Some(session) = view.session.as_ref() else {
        return Ok(Vec::new());
    };
    let request_id = session.manager_request_id.clone();

    let workspace = load_workspace(app)?;
    let existing = conversation_messages(&workspace, &conversation.id);
    let told = |version: Option<u32>, kind: conversation::ConversationMessageType| {
        existing
            .iter()
            .any(|entry| entry.message_type == kind && entry.proposal_version == version)
    };

    let mut messages = Vec::new();

    // One message per validated proposal version, never one per poll.
    if let Some(latest) = view.versions.iter().max_by_key(|entry| entry.version) {
        let version = Some(latest.version);
        if !told(
            version,
            conversation::ConversationMessageType::ProposalRevision,
        ) && !told(version, conversation::ConversationMessageType::Failure)
        {
            let mut record = if latest.validation.valid {
                let mut lines = vec![latest.proposal.summary.trim().to_string()];
                for reason in latest.proposal.team_size_reasons.iter().take(3) {
                    lines.push(format!("· {reason}"));
                }
                if !latest.comparison.reconciliation_actions.is_empty() {
                    lines.push(format!(
                        "I adjusted the plan where it did not meet FlagForge AI's rules: {}",
                        latest
                            .comparison
                            .reconciliation_actions
                            .iter()
                            .take(3)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("; ")
                    ));
                }
                conversation::message(
                    &conversation.id,
                    Some(&request_id),
                    conversation::MessageAuthor::Manager,
                    conversation::ConversationMessageType::ProposalRevision,
                    lines.join("\n"),
                    messages.len(),
                )
            } else {
                conversation::message(
                    &conversation.id,
                    Some(&request_id),
                    conversation::MessageAuthor::System,
                    conversation::ConversationMessageType::Failure,
                    format!(
                        "The Manager's plan could not be used, so FlagForge AI's own plan is shown instead. {}",
                        latest.validation.errors.join(" ")
                    ),
                    messages.len(),
                )
            };
            record.proposal_version = version;
            messages.push(record);
        }
    }

    // Its questions, once, and only while they are still open.
    if session.status == brain::ManagerBrainSessionStatus::NeedsUserInput
        && !view.questions.is_empty()
        && !existing.iter().any(|entry| {
            entry.message_type == conversation::ConversationMessageType::ClarificationQuestion
                && entry.content.contains(&view.questions[0])
        })
    {
        messages.push(conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ClarificationQuestion,
            view.questions.join("\n"),
            messages.len(),
        ));
    }

    // And anything that stopped it, once.
    if let Some(summary) = session.failure_summary.as_deref() {
        if !existing.iter().any(|entry| entry.content.contains(summary)) {
            messages.push(conversation::message(
                &conversation.id,
                Some(&request_id),
                conversation::MessageAuthor::System,
                conversation::ConversationMessageType::Warning,
                summary.to_string(),
                messages.len(),
            ));
        }
    }

    Ok(messages)
}

/// Pushes an already-approved plan along: start what can start, send what can
/// be sent, and say what happened.
///
/// Every gate is still the dispatcher's. This only decides *when* to ask, and
/// the autonomy mode decides whether it may ask at all.
async fn pump_dispatch(
    app: &AppHandle,
    conversation: &mut conversation::ManagerConversation,
    index: usize,
) -> Result<Vec<conversation::ManagerConversationMessage>, String> {
    let mut messages = Vec::new();
    if !conversation.autonomy_mode.may_dispatch_approved_work() {
        return Ok(messages);
    }
    let Some(request_id) = conversation.active_request_id.clone() else {
        return Ok(messages);
    };

    let workspace = load_workspace(app)?;
    let Ok((request, graph)) = load_plan(&workspace, &request_id) else {
        return Ok(messages);
    };
    // Approval is the gate, in every mode. Nothing before it reaches here.
    if !matches!(
        request.status,
        manager::ManagerRequestStatus::Approved
            | manager::ManagerRequestStatus::Dispatching
            | manager::ManagerRequestStatus::Running
    ) {
        return Ok(messages);
    }

    if blocking_questions_open(&workspace, &request_id) {
        return Ok(messages);
    }
    let state = manager_state(app.clone(), request.workspace_configuration_id.clone())?;
    for task in &graph.tasks {
        let status = state
            .dispatch_status
            .get(&task.id)
            .copied()
            .unwrap_or(manager::PromptDispatchStatus::WaitingForTerminal);

        match status {
            // A dependency finished: this one may now have its own session.
            manager::PromptDispatchStatus::WaitingForTerminal
                if task.status != manager::ManagerTaskStatus::WaitingForDependency =>
            {
                if execute_manager_assignment(app.clone(), request_id.clone(), task.id.clone())
                    .await
                    .is_ok()
                {
                    messages.push(conversation::message(
                        &conversation.id,
                        Some(&request_id),
                        conversation::MessageAuthor::Manager,
                        conversation::ConversationMessageType::ExecutionUpdate,
                        format!(
                            "Starting {} with {} — its prerequisite finished.",
                            task.title,
                            runtime_display_name(&task.routing.selected_runtime_id)
                        ),
                        index + messages.len(),
                    ));
                }
            }
            // The CLI is asking something only the user may answer. Say so
            // plainly rather than describing it as still starting.
            manager::PromptDispatchStatus::WaitingForUser => {
                if let Some(message) = say_once(
                    app,
                    conversation,
                    &request_id,
                    &format!(
                        "“{}” requires attention: its CLI is asking you something in its own terminal. Open it and answer there — FlagForge AI never answers one of these for you, so nothing has been sent.",
                        task.title
                    ),
                    index + messages.len(),
                )? {
                    messages.push(message);
                }
            }
            // Its session is up but its CLI has not settled yet. Said once, so
            // the user knows nothing is stuck.
            manager::PromptDispatchStatus::StartingSession => {
                if let Some(message) = say_once(
                    app,
                    conversation,
                    &request_id,
                    &format!(
                        "Waiting for {} to become ready in “{}”.",
                        runtime_display_name(&task.routing.selected_runtime_id),
                        task.title
                    ),
                    index + messages.len(),
                )? {
                    messages.push(message);
                }
            }
            // The CLI is up and quiet: this is the moment the prompt goes. A
            // refusal is one the dispatcher owns and is shown in the activity
            // panel, not announced again on every poll.
            manager::PromptDispatchStatus::ReadyToDispatch
                if dispatch_manager_prompt(
                    app.clone(),
                    request_id.clone(),
                    task.id.clone(),
                    false,
                )
                .is_ok() =>
            {
                messages.push(conversation::message(
                    &conversation.id,
                    Some(&request_id),
                    conversation::MessageAuthor::Manager,
                    conversation::ConversationMessageType::ExecutionUpdate,
                    format!(
                        "{} is ready. Assignment submitted to its terminal — it is working now.",
                        task.title
                    ),
                    index + messages.len(),
                ));
            }
            _ => {}
        }
    }

    Ok(messages)
}

/* --- watching the work, and checking it ---
 *
 * Everything below exists to keep one sentence true: a process exiting is not
 * a result. What ends an assignment here is the implementation phase stopping;
 * what *finishes* one is a check FlagForge AI ran itself.
 */

/// How long a worker's CLI must be quiet after its prompt was submitted before
/// FlagForge AI treats the implementation phase as over.
///
/// Long on purpose. A coding agent goes quiet for a while mid-task while it
/// thinks or waits on a build, so a short window would call a working agent
/// finished — and the cost of being early here is running verification against
/// half-written code.
///
/// ponytail: one fixed quiet window for every runtime and every task size;
/// per-runtime windows, or a CLI that reports its own idleness, if this ever
/// calls a thinking agent finished.
const AGENT_IDLE_MS: u64 = 90_000;

/// Says something in the conversation exactly once, however many polls happen.
fn say_once(
    app: &AppHandle,
    conversation: &conversation::ManagerConversation,
    request_id: &str,
    content: &str,
    index: usize,
) -> Result<Option<conversation::ManagerConversationMessage>, String> {
    let workspace = load_workspace(app)?;
    if conversation_messages(&workspace, &conversation.id)
        .iter()
        .any(|entry| entry.content == content)
    {
        return Ok(None);
    }
    Ok(Some(conversation::message(
        conversation.id.as_str(),
        Some(request_id),
        conversation::MessageAuthor::Manager,
        conversation::ConversationMessageType::ExecutionUpdate,
        content,
        index,
    )))
}

/// Moves running assignments along: notices the ones that need a person,
/// collects the claim from the ones that stopped, starts their verification,
/// and reports the result once every assignment has settled.
async fn pump_execution(
    app: &AppHandle,
    conversation: &mut conversation::ManagerConversation,
    index: usize,
) -> Result<Vec<conversation::ManagerConversationMessage>, String> {
    let mut messages = Vec::new();
    let Some(request_id) = conversation.active_request_id.clone() else {
        return Ok(messages);
    };
    let workspace = load_workspace(app)?;
    let Ok((request, graph)) = load_plan(&workspace, &request_id) else {
        return Ok(messages);
    };
    if !matches!(
        request.status,
        manager::ManagerRequestStatus::Approved
            | manager::ManagerRequestStatus::Dispatching
            | manager::ManagerRequestStatus::Running
    ) {
        return Ok(messages);
    }

    let sessions = session_manager(app);
    for task in &graph.tasks {
        // Only assignments whose prompt really went. Nothing before that has an
        // implementation phase to end.
        let Some(dispatch) = workspace
            .manager_dispatches
            .iter()
            .filter(|entry| {
                entry.manager_task_id == task.id
                    && entry.status == manager::PromptDispatchStatus::Dispatched
            })
            .max_by_key(|entry| entry.dispatched_at.unwrap_or(entry.created_at))
        else {
            continue;
        };
        if matches!(
            task.status,
            manager::ManagerTaskStatus::Ended
                | manager::ManagerTaskStatus::Completed
                | manager::ManagerTaskStatus::Failed
                | manager::ManagerTaskStatus::Cancelled
        ) {
            continue;
        }

        let session_id = dispatch.runtime_session_id.clone().unwrap_or_default();
        let live = sessions
            .get_session(&session_id)
            .is_some_and(|record| record.status.is_live());
        let captured = sessions.captured_output(&session_id);

        // A CLI waiting on its own permission prompt is not working, and saying
        // it is would be the most misleading thing on the screen. FlagForge AI
        // reports it and does nothing else — the answer is the user's.
        if live {
            if let Some((output, _)) = captured.as_ref() {
                if output_mentions(&tail_of(output), PERMISSION_MARKERS) {
                    if let Some(message) = say_once(
                        app,
                        conversation,
                        &request_id,
                        &format!(
                            "“{}” requires permission. Open its terminal to answer — FlagForge AI never answers a CLI's permission prompt for you.",
                            task.title
                        ),
                        index + messages.len(),
                    )? {
                        messages.push(message);
                    }
                    continue;
                }
                if output_mentions(&tail_of(output), USAGE_MARKERS) {
                    if let Some(message) = say_once(
                        app,
                        conversation,
                        &request_id,
                        &format!(
                            "“{}” reported a usage limit on your account. Open its terminal to see what it said.",
                            task.title
                        ),
                        index + messages.len(),
                    )? {
                        messages.push(message);
                    }
                    continue;
                }
            }
            // Quiet is only meaningful measured from the submission. Without
            // this, an agent whose session had been idle while its CLI started
            // would be declared finished in the same poll its prompt went —
            // before it had a chance to print anything at all.
            let since_submitted = store::now_millis().saturating_sub(
                dispatch
                    .submitted_at
                    .or(dispatch.dispatched_at)
                    .unwrap_or(dispatch.created_at),
            );
            if since_submitted < AGENT_IDLE_MS
                || !sessions.output_settled(&session_id, AGENT_IDLE_MS)
            {
                continue;
            }
        }

        // Either the process is gone or its CLI has been quiet long enough that
        // the implementation phase is over. Neither is proof of anything, so
        // what happens next is a check, not a completion.
        let (output, truncated) = captured.unwrap_or_default();
        let report = verify::parse_completion_report(
            &request_id,
            &task.id,
            task.prompt_version,
            &output,
            truncated,
        );

        let ending = task.clone();
        let saved_report = report.clone();
        with_workspace(app, |workspace| {
            let (_, mut graph) = load_plan(workspace, &request_id)?;
            if let Some(entry) = graph.tasks.iter_mut().find(|entry| entry.id == ending.id) {
                // `Ended`, never `Completed`. Only verification may do that.
                entry.status = manager::ManagerTaskStatus::Ended;
            }
            store_graph(workspace, graph);
            workspace
                .agent_completion_reports
                .push(saved_report.clone());
            workspace.manager_events.push(manager::event(
                &request_id,
                Some(&ending.id),
                manager::ManagerEventType::AssignmentEnded,
                format!(
                    "The implementation phase ended. The agent's own report is {}, and is treated as a claim.",
                    match saved_report.status {
                        verify::ReportStatus::Claimed => "recorded",
                        verify::ReportStatus::Malformed => "unreadable",
                        verify::ReportStatus::NotProvided => "missing",
                    }
                ),
                0,
            ));
            Ok(())
        })?;

        messages.push(conversation::message(
            &conversation.id,
            Some(&request_id),
            conversation::MessageAuthor::Manager,
            conversation::ConversationMessageType::ExecutionUpdate,
            format!(
                "“{}” finished its implementation{}. Running verification — nothing is called done until a check says so.",
                task.title,
                if live {
                    " and its terminal has gone quiet"
                } else {
                    " and its session ended"
                }
            ),
            index + messages.len(),
        ));

        start_verification(app, &request, task)?;
    }

    // Everything settled: one final report, once.
    if let Some(message) = final_report(app, conversation, index + messages.len()).await? {
        messages.push(message);
    }
    Ok(messages)
}

/// Roughly one screenful of a TUI's text, after its escape codes are gone.
///
/// A full-screen CLI repaints in place, so its stream is every screen it has
/// ever drawn, one after another. Deciding "is it asking me something" from all
/// of that answers a different question — "did it ever ask me something" — and
/// a trust dialog the user already answered would then block the assignment
/// forever. This is a heuristic and is meant to read as one: it is what the CLI
/// is showing *now*, near enough.
///
/// ponytail: character-count approximation of a screen; parse the stream with a
/// real terminal emulator if a CLI ever paints a prompt further up than this.
const VISIBLE_TAIL_CHARS: usize = 1_500;

/// Sequences that mean everything before them is off screen.
const SCREEN_CLEARS: &[&str] = &["\x1b[2J", "\x1b[3J", "\x1b[?1049h", "\x1b[?1049l"];

/// What a session is showing right now, as far as FlagForge AI can tell.
fn tail_of(output: &str) -> String {
    // A clear is exact where the character count is only approximate, so it
    // wins when the CLI emits one. Claude Code does; Codex repaints instead.
    let current = SCREEN_CLEARS
        .iter()
        .filter_map(|marker| output.rfind(marker).map(|at| at + marker.len()))
        .max()
        .map(|at| &output[at..])
        .unwrap_or(output);

    let plain = verify::strip_ansi(current);
    let start = plain.len().saturating_sub(VISIBLE_TAIL_CHARS);
    plain
        .char_indices()
        .find(|(index, _)| *index >= start)
        .map(|(index, _)| plain[index..].to_string())
        .unwrap_or(plain)
}

/// Records the checks for one assignment and runs the automatic ones.
///
/// The rows are written first, as `running`, so the screen shows what is being
/// checked while it happens. The commands themselves are FlagForge AI's own
/// detected ones and go through [`verify::runnable`] before anything is
/// spawned — an agent's output never becomes a command.
fn start_verification(
    app: &AppHandle,
    request: &manager::ManagerRequest,
    task: &manager::ManagerTask,
) -> Result<(), String> {
    let workspace = load_workspace(app)?;
    // Already planned for this assignment: never checked twice.
    if workspace
        .verification_results
        .iter()
        .any(|entry| entry.assignment_id == task.id)
    {
        return Ok(());
    }

    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .cloned()
        .ok_or_else(|| "That workspace's project is not in FlagForge AI.".to_string())?;
    let root = validate_project_path(&project.canonical_path)?;
    let context = context::build(&root, &request.user_request, &ContextLimits::default());

    let checks = verify::plan_checks(&task.id, &task.proof_requirements, &context);
    let rows: Vec<verify::VerificationResult> = checks
        .iter()
        .enumerate()
        .map(|(index, check)| verify::pending_result(&request.id, &task.id, check, index))
        .collect();

    let stored = rows.clone();
    with_workspace(app, |workspace| {
        workspace.verification_results.extend(stored.clone());
        workspace.manager_events.push(manager::event(
            &request.id,
            Some(&task.id),
            manager::ManagerEventType::PromptQualityChecked,
            format!("Verification started: {} check(s).", stored.len()),
            0,
        ));
        Ok(())
    })?;

    // The checks themselves run off the poll: a build takes minutes and the
    // screen must stay answerable while it does.
    let running: Vec<(String, String, verify::VerificationType)> = rows
        .iter()
        .filter(|row| row.status == verify::VerificationStatus::Running)
        .map(|row| (row.id.clone(), row.command.clone(), row.verification_type))
        .collect();
    if running.is_empty() {
        return Ok(());
    }

    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for (id, command, kind) in running {
            let (status, summary, evidence) =
                verify::run_check(&root, &command, verify::CHECK_TIMEOUT_MS);
            // An exit code is not always the whole answer: an empty diff is a
            // failed "something changed", not a passed one.
            let (status, override_summary) = verify::interpret(kind, status, &evidence);
            let summary = override_summary.unwrap_or(summary);
            let _ = with_workspace(&app, |workspace| {
                if let Some(row) = workspace
                    .verification_results
                    .iter_mut()
                    .find(|entry| entry.id == id)
                {
                    row.status = status;
                    row.summary = summary.clone();
                    row.evidence_reference = evidence.clone();
                    row.finished_at = Some(store::now_millis());
                }
                Ok(())
            });
        }
    });

    Ok(())
}

/// The Manager's closing message, written once every assignment has settled.
async fn final_report(
    app: &AppHandle,
    conversation: &mut conversation::ManagerConversation,
    index: usize,
) -> Result<Option<conversation::ManagerConversationMessage>, String> {
    let Some(request_id) = conversation.active_request_id.clone() else {
        return Ok(None);
    };
    let workspace = load_workspace(app)?;
    let Ok((request, graph)) = load_plan(&workspace, &request_id) else {
        return Ok(None);
    };
    if graph.tasks.is_empty() {
        return Ok(None);
    }

    // Every assignment has to have stopped, and every check it started has to
    // have finished, before anything final is said.
    let mut verdicts: Vec<(manager::ManagerTask, verify::CompletionVerdict)> = Vec::new();
    for task in &graph.tasks {
        if !matches!(
            task.status,
            manager::ManagerTaskStatus::Ended
                | manager::ManagerTaskStatus::Completed
                | manager::ManagerTaskStatus::Failed
                | manager::ManagerTaskStatus::Cancelled
        ) {
            return Ok(None);
        }
        let (_, results) = records::assignment_outcome(&workspace, &task.id);
        let owned: Vec<verify::VerificationResult> = results.into_iter().cloned().collect();
        let verdict = verify::verdict(&owned);
        if verdict == verify::CompletionVerdict::VerificationRunning {
            return Ok(None);
        }
        verdicts.push((task.clone(), verdict));
    }

    // The verdict, before anything is written, so the closing message can be
    // deduplicated on *what it says* rather than on having been said. A plan
    // that reached "one check needs you" and then had that check confirmed has
    // a genuinely different outcome to report, and must be allowed to say so.
    let overall = if verdicts
        .iter()
        .all(|(_, verdict)| *verdict == verify::CompletionVerdict::Completed)
    {
        verify::CompletionVerdict::Completed
    } else if verdicts
        .iter()
        .any(|(_, verdict)| *verdict == verify::CompletionVerdict::VerificationFailed)
    {
        verify::CompletionVerdict::VerificationFailed
    } else if verdicts
        .iter()
        .any(|(_, verdict)| *verdict == verify::CompletionVerdict::AwaitingUserConfirmation)
    {
        verify::CompletionVerdict::AwaitingUserConfirmation
    } else {
        verify::CompletionVerdict::Unverified
    };

    if workspace.manager_conversation_messages.iter().any(|entry| {
        entry.conversation_id == conversation.id
            && entry.request_id.as_deref() == Some(request_id.as_str())
            && entry.message_type == conversation::ConversationMessageType::FinalReport
            && entry.content.starts_with(overall.message())
    }) {
        return Ok(None);
    }

    // Anything a check really ran is a command known to work in this project,
    // which is a better source for run instructions than detection alone.
    let commands_verified: Vec<String> = workspace
        .verification_results
        .iter()
        .filter(|entry| {
            entry.manager_request_id == request_id
                && entry.status == verify::VerificationStatus::Passed
        })
        .map(|entry| entry.command.clone())
        .collect();

    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == request.project_id)
        .cloned();
    let instructions = match project
        .as_ref()
        .and_then(|project| validate_project_path(&project.canonical_path).ok())
    {
        Some(root) => Some(verify::run_instructions(
            &context::build(&root, &request.user_request, &ContextLimits::default()),
            &commands_verified,
        )),
        None => None,
    };

    let mut lines = vec![overall.message().to_string(), String::new()];

    let claims: Vec<String> = graph
        .tasks
        .iter()
        .filter_map(|task| {
            records::assignment_outcome(&workspace, &task.id)
                .0
                .map(|report| (task, report))
        })
        .flat_map(|(_, report)| report.files_changed.clone())
        .collect();
    if claims.is_empty() {
        lines.push(
            "Files changed: the agents did not report a file list FlagForge AI could read. Open their terminals, or check `git status`."
                .to_string(),
        );
    } else {
        lines.push("Files the agents reported changing:".to_string());
        for file in claims.iter().take(12) {
            lines.push(format!("· {file}"));
        }
    }
    lines.push(String::new());

    lines.push("Checks:".to_string());
    let results: Vec<&verify::VerificationResult> = workspace
        .verification_results
        .iter()
        .filter(|entry| entry.manager_request_id == request_id)
        .collect();
    if results.is_empty() {
        lines.push("· nothing was checked".to_string());
    }
    for result in results {
        lines.push(format!(
            "· {} — {}",
            result.command,
            match result.status {
                verify::VerificationStatus::Passed => "passed".to_string(),
                verify::VerificationStatus::Failed => format!("failed. {}", result.summary),
                verify::VerificationStatus::RequiresUserCheck =>
                    "needs you to look at it".to_string(),
                verify::VerificationStatus::NotAvailable =>
                    "this project documents no way to check it".to_string(),
                verify::VerificationStatus::Blocked => "could not be run".to_string(),
                verify::VerificationStatus::Pending | verify::VerificationStatus::Running =>
                    "still running".to_string(),
            }
        ));
    }

    if overall == verify::CompletionVerdict::VerificationFailed {
        lines.push(String::new());
        lines.push("What to do next:".to_string());
        lines.push("· Open the agent's terminal to read the failure in full.".to_string());
        lines.push(
            "· Or tell me what is wrong and I will send a correction to that same agent."
                .to_string(),
        );
    }

    lines.push(String::new());
    match instructions {
        Some(instructions) if instructions.confirmed => {
            lines.push(format!(
                "How to run and check the result ({} project):",
                instructions.project_kind
            ));
            for (number, step) in instructions.steps.iter().enumerate() {
                lines.push(format!("{}. {step}", number + 1));
            }
        }
        _ => lines.push(
            "I could not confirm the correct run command. Nothing in this project told me how it starts, and I will not guess one."
                .to_string(),
        ),
    }

    // Statuses follow the verdict, not the other way round.
    let final_status = match overall {
        verify::CompletionVerdict::Completed => manager::ManagerRequestStatus::Completed,
        verify::CompletionVerdict::VerificationFailed => manager::ManagerRequestStatus::Blocked,
        _ => manager::ManagerRequestStatus::PartiallyCompleted,
    };
    let completed: Vec<String> = verdicts
        .iter()
        .filter(|(_, verdict)| *verdict == verify::CompletionVerdict::Completed)
        .map(|(task, _)| task.id.clone())
        .collect();
    with_workspace(app, |workspace| {
        let (_, mut graph) = load_plan(workspace, &request_id)?;
        for task in graph.tasks.iter_mut() {
            // Both directions. A criterion the user rejects takes "completed"
            // back off an assignment that had it, rather than leaving a stale
            // green state next to a failed check.
            if completed.contains(&task.id) {
                task.status = manager::ManagerTaskStatus::Completed;
            } else if task.status == manager::ManagerTaskStatus::Completed {
                task.status = manager::ManagerTaskStatus::Ended;
            }
        }
        store_graph(workspace, graph);
        if let Some(entry) = workspace
            .manager_requests
            .iter_mut()
            .find(|entry| entry.id == request_id)
        {
            entry.status = final_status;
            entry.updated_at = store::now_millis();
        }
        Ok(())
    })?;

    Ok(Some(conversation::message(
        &conversation.id,
        Some(&request_id),
        conversation::MessageAuthor::Manager,
        conversation::ConversationMessageType::FinalReport,
        lines.join("\n"),
        index,
    )))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionCapacity {
    /// Sessions alive across the whole app right now.
    live: usize,
    /// The application-wide ceiling, whatever a workspace policy asks for.
    maximum: u32,
}

/// What the workspace status area reports. Counted from the live table, so a
/// pane can say the limit is reached without guessing.
#[tauri::command]
fn session_capacity(app: AppHandle) -> SessionCapacity {
    SessionCapacity {
        live: session_manager(&app).live_count(),
        maximum: session::machine_session_capacity(),
    }
}

/// Keystrokes — and pasted text — for one explicit session. Never logged and
/// never stored.
///
/// Off the main thread, because a PTY write blocks until the child reads it.
/// A keystroke drains instantly and this never mattered; a pasted prompt is
/// two orders of magnitude larger than the terminal's input buffer, so it is
/// handed over across many blocking writes and doing that on the UI thread
/// would freeze the window for as long as the agent took to read it.
///
/// Ordering is the renderer's to keep: it holds one write in flight per
/// session, so the pieces of a paste cannot overtake each other here.
#[tauri::command]
async fn write_runtime_session_input(
    app: AppHandle,
    session_id: String,
    data: String,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        session_manager(&app).write_input(&session_id, data.as_bytes())
    })
    .await
    .map_err(|_| "That input did not reach the session.".to_string())?
}

/// Writes a whole prompt into one session and submits it, once.
///
/// A prompt is not keystrokes. Both CLIs are TUIs whose composers read a bare
/// newline as "send this line", so writing a multi-line prompt raw submits it
/// a line at a time — the first line becomes the prompt and the rest arrive as
/// follow-ups. This is the same bracketed-paste sequence every other prompt
/// dispatch uses, so the agent receives one message and one Enter.
#[tauri::command]
async fn submit_runtime_session_prompt(
    app: AppHandle,
    session_id: String,
    prompt: String,
    display_text: Option<String>,
    skill_metadata: Option<skills::SkillTurnMetadata>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        submit_session_prompt_with_display(
            &app,
            &session_id,
            &prompt,
            display_text.as_deref().unwrap_or(&prompt),
            skill_metadata.as_ref(),
        )
    })
    .await
    .map_err(|_| "Sending the prompt did not finish.".to_string())?
}

/// Resolves and submits one explicit skill action to exactly one live runtime
/// session. Raw terminal keystrokes remain untouched; this is a separate UI
/// action that goes through the same whole-prompt submission path.
#[tauri::command]
async fn submit_runtime_session_skill(
    app: AppHandle,
    session_id: String,
    raw_input: String,
) -> Result<skills::ResolvedSkillInvocation, String> {
    tauri::async_runtime::spawn_blocking(move || {
        publish_agent_overrides(&app);
        let sessions = session_manager(&app);
        let session = sessions
            .get_session(&session_id)
            .ok_or_else(|| "That session is not running.".to_string())?;
        let detections = runtime::detect_all();
        // The session is the authority for ownership. A terminal skill action
        // must never resolve against a different project selected in the UI.
        let project = match session.working_directory.clone() {
            Some(path) => Some(path),
            None => load_workspace(&app)?
                .projects
                .into_iter()
                .find(|project| project.id == session.project_id)
                .map(|project| project.canonical_path),
        };
        let resolution = skills::resolve_skill_invocation(
            &session.runtime_id,
            project.as_deref(),
            &raw_input,
            &detections,
            false,
        );
        let invocation = match resolution {
            skills::SkillResolution::Resolved { invocation } => invocation,
            skills::SkillResolution::Ambiguous { message, .. }
            | skills::SkillResolution::Invalid { message, .. } => return Err(message),
            skills::SkillResolution::NotSkill { .. } => {
                return Err(
                    "Choose a skill command such as /review before sending it to a terminal."
                        .to_string(),
                )
            }
        };
        let skill_metadata = invocation.turn_metadata();
        submit_session_prompt_with_display(
            &app,
            &session_id,
            &invocation.provider_text,
            &invocation.display_text,
            Some(&skill_metadata),
        )?;
        Ok(invocation)
    })
    .await
    .map_err(|error| format!("Skill delivery did not complete: {error}"))?
}

/// Types a prompt into a running session the way the renderer's send button
/// does: checkpoint first when the session belongs to a stack task, then the
/// runtime's own submission steps.
///
/// Blocking, and shared by the renderer command above, so a prompt is
/// submitted through exactly the same path, with the same checkpoint
/// guarantee, as one the user typed.
fn submit_session_prompt_with_display<R: tauri::Runtime>(
    app: &AppHandle<R>,
    session_id: &str,
    prompt: &str,
    display_text: &str,
    skill_metadata: Option<&skills::SkillTurnMetadata>,
) -> Result<(), String> {
    let sessions = session_manager(app);
    let session = sessions
        .get_session(session_id)
        .ok_or_else(|| "That session is not running.".to_string())?;
    // A prompt into a stack task's session is an agent run beginning:
    // the state before it is checkpointed first, labeled with the prompt.
    // A checkpoint that cannot be made blocks the send — silently losing
    // the way back is the one failure this feature exists to prevent.
    if let Some(task_id) = session.task_id.as_deref() {
        if let Some(record) = load_workspace(app)?.stack_tasks.iter().find(|task| {
            task.id == task_id
                && task.status != stack::StackTaskStatus::Discarded
                && task.status != stack::StackTaskStatus::Merged
        }) {
            stack::checkpoint(record, display_text)?;
        }
    }
    sessions.submit_prompt(session_id, prompt)?;
    let mut event = serde_json::json!({ "content": credentials::redact(display_text) });
    if let Some(metadata) = skill_metadata {
        event["skill"] = serde_json::to_value(metadata).unwrap_or_default();
    }
    app.state::<std::sync::Arc<remote::events::EventHub>>()
        .inner()
        .publish(
            remote::events::EventType::UserMessage,
            Some(&session.project_id),
            Some(session_id),
            None,
            None,
            event,
        );
    Ok(())
}

#[tauri::command]
fn resize_runtime_session(
    app: AppHandle,
    session_id: String,
    columns: u16,
    rows: u16,
) -> Result<(), String> {
    session_manager(&app).resize_session(&session_id, columns, rows)
}

/// Stops what a session is doing without ending it — the Ctrl-C a user would
/// press. The session stays open, and its own CLI decides what interrupting
/// means for it.
#[tauri::command]
fn interrupt_runtime_session(app: AppHandle, session_id: String) -> Result<(), String> {
    session_manager(&app).interrupt_session(&session_id)
}

#[tauri::command]
async fn stop_runtime_session(app: AppHandle, session_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let manager = session_manager(&app);
        let events = session_events(&app);

        if let Some(run_id) = manager
            .get_session(&session_id)
            .and_then(|record| record.agent_run_id)
        {
            let _ = with_workspace(&app, |workspace| {
                if let Some(run) = workspace
                    .agent_runs
                    .iter()
                    .find(|run| run.id == run_id)
                    .cloned()
                {
                    records::append_event(
                        workspace,
                        &run,
                        "process_stopping",
                        "Stopping the runtime process.",
                        serde_json::json!({}),
                    );
                }
                Ok(())
            });
        }

        manager.stop_session(&session_id, &events)
    })
    .await
    .map_err(|error| format!("The session could not be stopped: {error}"))?
}

#[tauri::command]
fn list_runtime_sessions(app: AppHandle) -> Vec<session::RuntimeSessionRecord> {
    session_manager(&app).list_sessions()
}

#[tauri::command]
fn get_runtime_session(
    app: AppHandle,
    session_id: String,
) -> Option<session::RuntimeSessionRecord> {
    session_manager(&app).get_session(&session_id)
}

/// Returns the retained activity for one exact session. Activity is never
/// looked up by project alone because several panes may share a project.
#[tauri::command]
fn terminal_activity(
    app: AppHandle,
    session_id: String,
) -> Option<agent_activity::TerminalActivitySnapshot> {
    let activity = app.state::<std::sync::Arc<agent_activity::ActivityManager>>();
    if activity.snapshot(&session_id).is_none() {
        if let Some(record) = session_manager(&app).get_session(&session_id) {
            if matches!(
                record.status,
                session::RuntimeSessionStatus::Preparing
                    | session::RuntimeSessionStatus::WaitingForConfirmation
                    | session::RuntimeSessionStatus::Starting
                    | session::RuntimeSessionStatus::Running
                    | session::RuntimeSessionStatus::Stopping
            ) {
                activity.start(
                    app.clone(),
                    &record,
                    session_manager(&app).process_id(&session_id),
                );
            }
        }
    }
    activity.snapshot(&session_id)
}

/// Lets the operator replace the automatic live header line for one running
/// terminal. Sending an empty value clears the override and resumes automatic
/// per-session file/command activity immediately.
#[tauri::command]
fn set_terminal_activity_summary(
    app: AppHandle,
    session_id: String,
    summary: Option<String>,
) -> Result<agent_activity::TerminalActivitySnapshot, String> {
    if terminal_activity(app.clone(), session_id.clone()).is_none() {
        return Err("That terminal session is no longer available.".to_string());
    }
    app.state::<std::sync::Arc<agent_activity::ActivityManager>>()
        .set_manual_task(&session_id, summary.as_deref())
}

/// Returns a bounded preview of a file this exact terminal recently changed.
/// The activity service revalidates both the session and the project-relative
/// path before reading anything.
#[tauri::command]
fn terminal_activity_file(
    app: AppHandle,
    session_id: String,
    path: String,
) -> Option<agent_activity::TerminalActivityFilePreview> {
    app.state::<std::sync::Arc<agent_activity::ActivityManager>>()
        .file_preview(&session_id, &path)
}

/// Bounded terminal bytes for a renderer that subscribed after the process
/// started or remounted after it finished.
#[tauri::command]
async fn runtime_session_output(
    app: AppHandle,
    session_id: String,
    from_sequence: Option<u64>,
) -> Result<Option<session::RuntimeOutputReplay>, String> {
    let manager = session_manager(&app);
    tauri::async_runtime::spawn_blocking(move || {
        manager.output_replay_from(&session_id, from_sequence)
    })
    .await
    .map_err(|error| format!("Terminal replay failed: {error}"))
}

/* --- saved workspace configurations ---
 *
 * A configuration is a saved terminal grid and the runtime assigned to each
 * pane. Creating one starts nothing: no CLI is run, no PTY is opened and the
 * selected folder is only validated, never written to.
 */

/// Every saved workspace, most recently opened first.
#[tauri::command]
fn list_workspace_configurations(
    app: AppHandle,
) -> Result<Vec<workspaces::WorkspaceConfiguration>, String> {
    let mut configurations = load_workspace(&app)?.workspace_configurations;
    configurations.sort_by_key(|configuration| std::cmp::Reverse(configuration.last_opened_at));
    Ok(configurations)
}

/// Saves a terminal grid for a project. The path is revalidated and the project
/// recorded first, so a configuration can never point at a folder FlagForge AI
/// cannot reach. Nothing is executed and the folder itself is left untouched.
#[tauri::command]
fn create_workspace_configuration(
    app: AppHandle,
    path: String,
    draft: workspaces::WorkspaceDraft,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    let canonical = validate_project_path(&path)?;
    let canonical_path = canonical.to_string_lossy().into_owned();
    let name = project_name(&canonical);
    let detection = detect_project(&canonical);

    with_workspace(&app, |workspace| {
        let project_id = records::touch_project(workspace, &canonical_path, &name, Some(detection));
        workspaces::create(workspace, &project_id, &draft)
    })
}

/// Adds one pane to the workspace already on screen.
///
/// The renderer may name the workspace and the agent that pane should offer,
/// and nothing else: `workspaces::add_terminal` mints the id, the position and
/// the name, and refuses a runtime FlagForge AI does not know how to launch.
/// Creating a pane starts no process — the pane arrives with a Start button,
/// exactly like one the setup wizard created.
#[tauri::command]
fn add_workspace_terminal(
    app: AppHandle,
    id: String,
    runtime_id: Option<String>,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    with_workspace(&app, |workspace| {
        workspaces::add_terminal(workspace, &id, runtime_id.as_deref())
    })
}

/// Removes one saved ProofSpace pane from its workspace. The updated workspace
/// is committed before process cleanup finishes so the renderer can redraw the
/// smaller grid immediately; live records stay attached until they are stopped.
#[tauri::command]
async fn delete_workspace_terminal(
    app: AppHandle,
    id: String,
    terminal_configuration_id: String,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _lifecycle = SWARM_LIFECYCLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        delete_workspace_terminal_locked(&app, &id, &terminal_configuration_id)
    })
    .await
    .map_err(|error| format!("That terminal could not be removed: {error}"))?
}

/// Validates and stages the smaller grid first, commits it, then cleans up the
/// exact pane's live sessions off the command's response path.
fn delete_workspace_terminal_locked(
    app: &AppHandle,
    id: &str,
    terminal_configuration_id: &str,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    {
        let _write = remote::api::workspace_write_lock();
        INSIDE_WORKSPACE.with(|inside| inside.set(true));
        let _reset = InsideWorkspace;

        let workspace = load_workspace(app)?;
        if workspace.read_only {
            return Err(workspace
                .migration_warnings
                .first()
                .cloned()
                .unwrap_or_else(|| "The stored workspace could not be read.".to_string()));
        }

        // Run every refusal and prove the replacement can be written before a
        // process is signalled. The candidate is in memory only; the durable
        // save happens immediately after this validation block.
        let mut candidate = workspace;
        workspaces::delete_terminal(&mut candidate, id, terminal_configuration_id)?;
        drop(records::stage_save(&workspace_file(app)?, &candidate)?);
    }

    let pane_session_ids: Vec<_> = session_manager(app)
        .list_sessions()
        .into_iter()
        .filter(|session| {
            session.workspace_configuration_id.as_deref() == Some(id)
                && session.terminal_configuration_id.as_deref() == Some(terminal_configuration_id)
        })
        .map(|session| (session.id, session.status.is_live()))
        .collect();
    let live_session_ids: Vec<_> = pane_session_ids
        .iter()
        .filter_map(|(session_id, live)| live.then_some(session_id.clone()))
        .collect();
    let configuration = with_workspace(app, |workspace| {
        workspaces::delete_terminal(workspace, id, terminal_configuration_id)
    })?;
    let all_pane_session_ids: Vec<_> = pane_session_ids
        .into_iter()
        .map(|(session_id, _)| session_id)
        .collect();

    let cleanup_app = app.clone();
    drop(tauri::async_runtime::spawn_blocking(move || {
        let _lifecycle = SWARM_LIFECYCLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let events = session_events(&cleanup_app);
        session_manager(&cleanup_app).stop_sessions(&live_session_ids, &events);
        // Live records are deliberately retained if a process did not finish;
        // forget_sessions removes only confirmed terminal records.
        session_manager(&cleanup_app).forget_sessions(&all_pane_session_ids);
    }));
    Ok(configuration)
}

#[tauri::command]
fn rename_workspace_configuration(
    app: AppHandle,
    id: String,
    name: String,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    with_workspace(&app, |workspace| workspaces::rename(workspace, &id, &name))
}

/// Points one saved pane at a different folder inside its project.
///
/// The renderer supplies a workspace id, a pane id and at most an absolute
/// path it got from the trusted folder picker. Rust re-validates everything —
/// the pane must belong to that workspace, and the folder must be real,
/// readable and inside the workspace's own project — before saving anything.
/// A `working_dir` of `None` returns the pane to the project root.
#[tauri::command]
fn set_terminal_working_dir(
    app: AppHandle,
    id: String,
    terminal_configuration_id: String,
    working_dir: Option<String>,
) -> Result<workspaces::WorkspaceConfiguration, String> {
    with_workspace(&app, |workspace| {
        workspaces::set_working_dir(
            workspace,
            &id,
            &terminal_configuration_id,
            working_dir.as_deref(),
        )
    })
}

#[derive(Debug, Clone, Copy)]
enum ExactArtifactKind {
    Directory,
    FileOrLink,
}

#[derive(Debug)]
struct ExactArtifactRemoval {
    path: PathBuf,
    kind: ExactArtifactKind,
    label: &'static str,
}

/// Validates one immediate app-owned child without following a child symlink.
/// A symlink is removed as a link; its target is never traversed or deleted.
fn exact_artifact_removal(
    root: &Path,
    path: PathBuf,
    label: &'static str,
) -> Result<Option<ExactArtifactRemoval>, String> {
    if path.parent() != Some(root) {
        return Err(format!(
            "The stored {label} path is not an exact child of FlagForge AI's managed folder. Nothing was deleted."
        ));
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("The {label} could not be inspected: {error}")),
    };
    if metadata.file_type().is_symlink() || metadata.is_file() {
        return Ok(Some(ExactArtifactRemoval {
            path,
            kind: ExactArtifactKind::FileOrLink,
            label,
        }));
    }
    if !metadata.is_dir() {
        return Err(format!(
            "The {label} is not a regular FlagForge AI artifact. Nothing was deleted."
        ));
    }
    let root = fs::canonicalize(root)
        .map_err(|error| format!("The managed {label} folder could not be inspected: {error}"))?;
    let resolved = fs::canonicalize(&path)
        .map_err(|error| format!("The {label} could not be inspected: {error}"))?;
    if resolved.parent() != Some(root.as_path()) {
        return Err(format!(
            "The {label} resolves outside FlagForge AI's managed folder. Nothing was deleted."
        ));
    }
    Ok(Some(ExactArtifactRemoval {
        path,
        kind: ExactArtifactKind::Directory,
        label,
    }))
}

fn remove_exact_artifact(target: &ExactArtifactRemoval) -> Result<(), String> {
    let result = match target.kind {
        ExactArtifactKind::Directory => fs::remove_dir_all(&target.path),
        ExactArtifactKind::FileOrLink => fs::remove_file(&target.path),
    };
    result.map_err(|error| format!("The {} could not be removed: {error}", target.label))
}

fn safe_artifact_component(value: &str, label: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 128
        || !value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
    {
        return Err(format!(
            "The stored {label} identity is not one FlagForge AI can safely remove. Nothing was deleted."
        ));
    }
    Ok(())
}

/// Every destructive step a ProofSwarm deletion is going to take, already
/// resolved and already safety-checked.
///
/// Resolving and destroying are separate phases because a refusal has to be
/// free: "this worktree has uncommitted work" and "this board directory is
/// shared" used to be discovered after the squad's five processes had already
/// been killed, which left the operator with a workspace that still existed
/// and agents that no longer did.
#[derive(Debug, Default)]
struct ProofSwarmRemovalPlan {
    repository: Option<PathBuf>,
    worktree_root: PathBuf,
    worktrees: Vec<worktrees::WorktreeRecord>,
    /// Each entry is the `(cwd, boards_root)` pair one board tree is addressed by.
    boards: Vec<(PathBuf, PathBuf)>,
    manager: Vec<ExactArtifactRemoval>,
    proofs: Vec<ExactArtifactRemoval>,
}

/// Resolves — and refuses — every disk artifact exclusively owned by one
/// ProofSwarm. Touches nothing: the caller stops processes and destroys only
/// after this has returned a plan and the replacement record has been staged.
fn plan_proofswarm_artifact_removal(
    app: &AppHandle,
    workspace: &records::Workspace,
    workspace_configuration_id: &str,
) -> Result<ProofSwarmRemovalPlan, String> {
    workspaces::validate_proofswarm_delete(workspace, workspace_configuration_id)?;
    let owned = workspaces::proofswarm_delete_ownership(workspace, workspace_configuration_id)?;
    let configuration = workspace
        .workspace_configurations
        .iter()
        .find(|entry| entry.id == workspace_configuration_id)
        .ok_or_else(|| "That workspace is no longer saved.".to_string())?;

    let active_worktrees: Vec<_> = workspace
        .swarm_worktrees
        .iter()
        .filter(|entry| {
            entry.workspace_configuration_id == workspace_configuration_id
                && entry.state == worktrees::WorktreeState::Active
        })
        .cloned()
        .collect();
    let worktree_root = swarm_worktree_root(app)?;
    let mut worktrees_to_remove = std::collections::BTreeMap::new();
    let repository = if active_worktrees.is_empty() {
        None
    } else {
        let project = workspace
            .projects
            .iter()
            .find(|entry| entry.id == configuration.project_id)
            .ok_or_else(|| "That ProofSwarm's project is no longer saved.".to_string())?;
        Some(validate_project_path(&project.canonical_path)?)
    };
    if let Some(repository) = repository.as_deref() {
        for record in &active_worktrees {
            // `None` means the worktree is no longer on disk: a retry after a
            // deletion that failed part-way through, or a folder the operator
            // removed. Every other artifact class here treats that as nothing
            // left to do; refusing made a half-deleted ProofSwarm impossible to
            // finish deleting, which is the defect the executor was already
            // fixed for.
            let Some(path) =
                worktrees::cleanup_preflight(repository, &worktree_root, record, true)?
            else {
                continue;
            };
            let shared = workspace.swarm_worktrees.iter().any(|other| {
                other.workspace_configuration_id != workspace_configuration_id
                    && other.state == worktrees::WorktreeState::Active
                    && (other.path == record.path
                        || fs::canonicalize(&other.path).is_ok_and(|other_path| other_path == path))
            });
            if shared {
                return Err(
                    "This saved swarm shares a legacy worktree path with another workspace. Nothing was deleted."
                        .to_string(),
                );
            }
            worktrees_to_remove
                .entry(path)
                .or_insert_with(|| record.clone());
        }
    }

    let target_runs: Vec<_> = workspace
        .swarm_runs
        .iter()
        .filter(|entry| entry.workspace_configuration_id == workspace_configuration_id)
        .collect();
    let surviving_runs: Vec<_> = workspace
        .swarm_runs
        .iter()
        .filter(|entry| entry.workspace_configuration_id != workspace_configuration_id)
        .collect();
    let mut board_targets = std::collections::BTreeMap::new();
    for run in &target_runs {
        if run.cwd.is_empty() && run.boards_root.is_empty() {
            continue;
        }
        if run.cwd.is_empty() || run.boards_root.is_empty() {
            return Err(
                "This saved swarm has an incomplete legacy board path. Nothing was deleted."
                    .to_string(),
            );
        }
        let cwd = PathBuf::from(&run.cwd);
        let boards = PathBuf::from(&run.boards_root);
        let Some(run_root) = squad_boards_run_root(&cwd, &boards)? else {
            continue;
        };
        for survivor in &surviving_runs {
            if survivor.boards_root.is_empty() {
                continue;
            }
            if survivor.boards_root == run.boards_root {
                return Err(
                    "This saved swarm shares a legacy board directory with another workspace. Nothing was deleted."
                        .to_string(),
                );
            }
            let Some(other_root) =
                squad_boards_run_root(Path::new(&survivor.cwd), Path::new(&survivor.boards_root))?
            else {
                continue;
            };
            if other_root == run_root {
                return Err(
                    "This saved swarm shares a legacy board directory with another workspace. Nothing was deleted."
                        .to_string(),
                );
            }
        }
        board_targets.entry(run_root).or_insert((cwd, boards));
    }

    let manager_root = app_data_file(app, "manager")?;
    let mut manager_targets = std::collections::BTreeMap::new();
    for request_id in &owned.request_ids {
        let path = brain::validate::request_directory(&manager_root, request_id)?;
        if let Some(target) = exact_artifact_removal(&manager_root, path, "Manager request folder")?
        {
            manager_targets.insert(target.path.clone(), target);
        }
    }

    let proofs_root = app_data_file(app, "proofswarm/proofs")?;
    let mut proof_targets = std::collections::BTreeMap::new();
    for swarm_id in &owned.swarm_ids {
        safe_artifact_component(swarm_id, "proof package")?;
        let path = proofs_root.join(swarm_id);
        let Some(target) = exact_artifact_removal(&proofs_root, path, "proof package folder")?
        else {
            continue;
        };
        let shared = workspace.swarm_proof_packages.iter().any(|package| {
            !owned.swarm_ids.contains(&package.swarm_id)
                && (Path::new(&package.folder) == target.path.as_path()
                    || (matches!(target.kind, ExactArtifactKind::Directory)
                        && fs::canonicalize(&package.folder)
                            .ok()
                            .zip(fs::canonicalize(&target.path).ok())
                            .is_some_and(|(left, right)| left == right)))
        });
        if shared {
            return Err(
                "This saved swarm shares a legacy proof-package folder with another workspace. Nothing was deleted."
                    .to_string(),
            );
        }
        proof_targets.insert(target.path.clone(), target);
    }

    // No disk mutation has occurred, and none occurs in this function at all.
    Ok(ProofSwarmRemovalPlan {
        repository,
        worktree_root,
        worktrees: worktrees_to_remove.into_values().collect(),
        boards: board_targets.into_values().collect(),
        manager: manager_targets.into_values().collect(),
        proofs: proof_targets.into_values().collect(),
    })
}

/// Carries out an already-approved plan. A failure part-way through leaves the
/// workspace record uncommitted on purpose: the record is what lets the
/// operator retry, and a retry re-plans, skipping whatever is already gone.
fn execute_proofswarm_removal_plan(plan: ProofSwarmRemovalPlan) -> Result<(), String> {
    if let Some(repository) = plan.repository.as_deref() {
        for mut record in plan.worktrees {
            worktrees::cleanup(repository, &plan.worktree_root, &mut record, true)?;
        }
    }
    for (cwd, boards) in plan.boards {
        remove_squad_boards(&cwd, &boards)?;
    }
    for target in plan.manager {
        remove_exact_artifact(&target)?;
    }
    for target in plan.proofs {
        remove_exact_artifact(&target)?;
    }
    Ok(())
}

/// Deletes a saved grid. ProofSpace retains its config-only behavior;
/// ProofSwarm additionally removes its sessions, run records, and exclusively
/// owned Manager, worktree, board, and proof-package artifacts. Shared project,
/// task, and plan history is retained.
#[tauri::command]
async fn delete_workspace_configuration(
    app: AppHandle,
    id: String,
) -> Result<Vec<workspaces::WorkspaceConfiguration>, String> {
    // Off the IPC thread, like every other command that waits on a process:
    // deletion stops PTYs, runs `git worktree remove` and removes directories,
    // and doing that inline froze the window for as long as it took.
    tauri::async_runtime::spawn_blocking(move || {
        // Deletion is a lifecycle operation like launching and restarting, and
        // shares their lock. Without it, deletion could read the live sessions,
        // a concurrent launch or restart could start a PTY against the same
        // workspace, and deletion would then forget the workspace out from
        // under a process no record owned any more.
        let _lifecycle = SWARM_LIFECYCLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        delete_workspace_configuration_locked(&app, &id)
    })
    .await
    .map_err(|error| format!("That workspace could not be deleted: {error}"))?
}

/// The whole deletion, in the one order that is safe:
/// resolve and refuse, prove the record can be written, stop, destroy, commit.
///
/// The workspace lock is deliberately **not** held across the stop. A child
/// that exits reports it on its own thread, and that report writes the
/// workspace — so holding the lock while waiting for the child to die is a
/// deadlock: the waiter blocks on the lock, the stop never observes
/// finalisation, and the deletion times out and refuses having already killed
/// every agent. `SWARM_LIFECYCLE`, held by the caller for the whole operation,
/// is what keeps a concurrent launch or restart out.
fn delete_workspace_configuration_locked(
    app: &AppHandle,
    id: &str,
) -> Result<Vec<workspaces::WorkspaceConfiguration>, String> {
    // Phase 1 and 2 run under the workspace lock, which is released before
    // anything is stopped or removed.
    let (is_swarm, plan) = {
        let _write = remote::api::workspace_write_lock();
        INSIDE_WORKSPACE.with(|inside| inside.set(true));
        let _reset = InsideWorkspace;

        let mut workspace = load_workspace(app)?;
        // Checked before anything is looked up: an unreadable file loads as an
        // empty workspace, and "no such configuration" would then report a
        // deletion that never happened over records that are all still there.
        if workspace.read_only {
            return Err(workspace
                .migration_warnings
                .first()
                .cloned()
                .unwrap_or_else(|| "The stored workspace could not be read.".to_string()));
        }
        let Some(configuration) = workspace
            .workspace_configurations
            .iter()
            .find(|configuration| configuration.id == id)
        else {
            return Ok(sorted_configurations(&workspace));
        };
        let is_swarm = configuration.product_mode == workspaces::ProductMode::ProofSwarm;

        // Phase 1: everything that can refuse. An unsafe worktree, a shared
        // board directory or an unreadable record has to leave the squad
        // running, and every one of these checks happens before a single
        // process is signalled.
        let plan = if is_swarm {
            Some(plan_proofswarm_artifact_removal(app, &workspace, id)?)
        } else {
            None
        };

        // Phase 2: prove the replacement record can actually be written.
        // Staging it — serialising, writing, reading back and parsing — is how
        // an unwritable or full app-data folder is discovered while the
        // worktrees, boards and proof packages it names are all still on disk.
        // The staged file is then discarded: the durable write happens in
        // phase 4 against whatever the workspace looks like by then, so a
        // heartbeat that ran in between is not overwritten by a stale copy.
        workspaces::delete(&mut workspace, id)?;
        drop(records::stage_save(&workspace_file(app)?, &workspace)?);
        (is_swarm, plan)
    };

    // Phase 3: destroy, with no workspace lock held. Pane-less Manager sessions
    // are deliberately absent from `live_in_workspace`; deletion must still
    // stop them before their only ownership record disappears.
    let live_session_ids: Vec<_> = session_manager(app)
        .list_sessions()
        .into_iter()
        .filter(|session| {
            session.workspace_configuration_id.as_deref() == Some(id) && session.status.is_live()
        })
        .map(|session| session.id)
        .collect();
    let stopped = session_manager(app).stop_sessions(&live_session_ids, &session_events(app));
    if live_session_ids
        .iter()
        .any(|session_id| !stopped.contains(session_id))
    {
        // Stopping is the first destructive step, so this refusal is not free:
        // the panes have been signalled. The workspace is kept anyway, because
        // a record the operator can retry is worth more than a tidy list, and
        // the message says what actually happened rather than claiming nothing did.
        return Err(
            "FlagForge AI signalled this workspace's processes but could not confirm they all ended, so the workspace was kept. Try deleting it again."
                .to_string(),
        );
    }
    if is_swarm {
        if let Some(plan) = plan {
            execute_proofswarm_removal_plan(plan)?;
        }
    }

    // Phase 4: commit, against the current workspace rather than the snapshot
    // phase 1 read.
    let configurations = with_workspace(app, |workspace| {
        workspaces::delete(workspace, id)?;
        Ok(sorted_configurations(workspace))
    })?;
    session_manager(app).forget_workspace_sessions(id);
    Ok(configurations)
}

/// Most-recently-opened first, which is the order the sidebar renders.
fn sorted_configurations(
    workspace: &records::Workspace,
) -> Vec<workspaces::WorkspaceConfiguration> {
    let mut configurations = workspace.workspace_configurations.clone();
    configurations.sort_by_key(|configuration| std::cmp::Reverse(configuration.last_opened_at));
    configurations
}

/// Reopens a saved workspace: records the time and hands back the configuration
/// with its project. Still starts nothing.
#[tauri::command]
fn open_workspace_configuration(app: AppHandle, id: String) -> Result<OpenedWorkspace, String> {
    with_workspace(&app, |workspace| {
        let configuration = workspaces::touch_opened(workspace, &id)?;
        let project = workspace
            .projects
            .iter()
            .find(|project| project.id == configuration.project_id)
            .cloned()
            .ok_or_else(|| "That workspace's project is no longer in FlagForge AI.".to_string())?;
        Ok(OpenedWorkspace {
            configuration,
            project,
        })
    })
}

/// Opens ProofSwarm for an already recorded project. One project record is
/// shared across products; only the mode-owned workspace/conversation differs.
#[tauri::command]
fn open_proofswarm_workspace(
    app: AppHandle,
    project_id: String,
) -> Result<OpenedWorkspace, String> {
    with_workspace(&app, |workspace| {
        let configuration = workspaces::open_proofswarm(workspace, &project_id)?;
        let project = workspace
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .cloned()
            .ok_or_else(|| "That project is no longer in FlagForge AI.".to_string())?;
        Ok(OpenedWorkspace {
            configuration,
            project,
        })
    })
}

/// Credential status only. A stored key is never returned, in any form.
#[tauri::command]
fn provider_settings() -> Vec<CredentialStatus> {
    let store = credential_store();
    let catalog = ModelCatalog::builtin();

    catalog
        .providers
        .iter()
        .map(|provider| {
            if !provider.requires_credentials {
                return CredentialStatus {
                    provider_id: provider.provider_id.clone(),
                    configured: true,
                    enabled: provider.enabled,
                    validation_status: "notRequired".to_string(),
                    provider_availability: if provider.available_for_planning {
                        "available".to_string()
                    } else {
                        "unavailable".to_string()
                    },
                    last_four_characters: None,
                    error_summary: None,
                };
            }

            let mut status = store.status(&provider.provider_id);
            status.enabled = provider.enabled;
            status
        })
        .collect()
}

#[tauri::command]
fn save_provider_credential(
    app: AppHandle,
    provider_id: String,
    secret: String,
) -> Result<CredentialStatus, String> {
    let status = credential_store()
        .save(&provider_id, &secret)
        .map_err(|error| error.message())?;
    // A gateway key is saved under the same store, and the resolved launch
    // environments were built without it: rebuild them so the next launch
    // sees the new key.
    publish_agent_overrides(&app);
    Ok(status)
}

#[tauri::command]
fn remove_provider_credential(
    app: AppHandle,
    provider_id: String,
) -> Result<CredentialStatus, String> {
    let status = credential_store()
        .remove(&provider_id)
        .map_err(|error| error.message())?;
    publish_agent_overrides(&app);
    Ok(status)
}

/* --- plugins: third-party services agents act through --- */

/// The catalog, connections and per-agent assignments in one view. A stored
/// token is never returned, in any form.
#[tauri::command]
async fn plugin_state() -> Result<plugins::PluginsView, String> {
    tauri::async_runtime::spawn_blocking(plugins::view)
        .await
        .map_err(|error| format!("Plugin state did not load: {error}"))
}

#[tauri::command]
fn connect_plugin(
    plugin_id: String,
    secret: Option<String>,
    endpoint: Option<String>,
    client_id: Option<String>,
    client_secret: Option<String>,
    database: Option<plugins::DatabaseInput>,
) -> Result<plugins::PluginsView, String> {
    let oauth_client = match (client_id.as_deref(), client_secret.as_deref()) {
        (Some(id), Some(secret)) => Some((id, secret)),
        _ => None,
    };
    plugins::connect(
        &plugin_id,
        secret.as_deref(),
        endpoint.as_deref(),
        oauth_client,
        database.as_ref(),
    )
}

#[tauri::command]
fn disconnect_plugin(plugin_id: String) -> Result<plugins::PluginsView, String> {
    plugins::disconnect(&plugin_id)
}

#[tauri::command]
fn set_plugin_agents(
    plugin_id: String,
    agent_ids: Vec<String>,
) -> Result<plugins::PluginsView, String> {
    plugins::set_enabled_agents(&plugin_id, &agent_ids)
}

/// Checks one live connection against its real endpoint and records what the
/// provider answers. Returns the refreshed machine either way; only a
/// provider that cannot be reached at all is reported as an error.
#[tauri::command]
fn verify_plugin_connection(plugin_id: String) -> Result<plugins::PluginsView, String> {
    plugins::verify_connection(&plugin_id)
}

/* --- provider OAuth lifecycle --- */

/// Whether one provider can run ProofStack-owned OAuth, and the metadata the
/// renderer needs to offer it. Carries no client secret — only that one
/// exists and which scopes would be requested. Explicit environment
/// configuration wins; otherwise any hosted sign-in plugin qualifies, since
/// its endpoints are discovered from the MCP server itself at connect time.
#[tauri::command]
fn provider_oauth_config(provider_id: String) -> oauth::OAuthConfigView {
    if let Ok(config) = oauth::ProviderOAuthConfig::from_env(&provider_id) {
        return oauth::OAuthConfigView::configured(&config);
    }
    let offerable = plugins::definition(&provider_id).filter(|entry| {
        matches!(
            entry.auth_kind,
            plugins::PluginAuthKind::OAuth | plugins::PluginAuthKind::OAuthClient
        ) && matches!(
            entry.transport,
            Some(plugins::PluginTransport::Remote { .. })
        )
    });
    if let Some(entry) = offerable {
        oauth::OAuthConfigView {
            provider_id: provider_id.clone(),
            configured: true,
            authorization_endpoint: None,
            // Shown on the connect screen for providers that demand their
            // own registered redirect URI (the user's own OAuth client).
            redirect_uri: matches!(entry.auth_kind, plugins::PluginAuthKind::OAuthClient)
                .then(|| mcp_oauth::redirect_uri_hint().ok())
                .flatten(),
            scopes: Vec::new(),
            pkce: oauth::PkcePolicy::Required,
            token_endpoint_auth: oauth::TokenEndpointAuthMethod::None,
            configuration_error: None,
        }
    } else {
        match oauth::ProviderOAuthConfig::from_env(&provider_id) {
            Ok(config) => oauth::OAuthConfigView::configured(&config),
            Err(error) => oauth::OAuthConfigView::unavailable(&provider_id, &error),
        }
    }
}

/// Starts one ProofStack-owned OAuth authorization for a provider whose
/// client configuration exists in the environment. Browser opening belongs to
/// the native layer too: renderer-side opener calls can resolve without a
/// browser actually appearing on some packaged desktop builds. Keeping start
/// + open together also means a failed open cannot leave a fake pending flow.
#[tauri::command]
async fn start_provider_oauth(
    app: AppHandle,
    provider_id: String,
) -> Result<oauth::AuthorizationRequestView, String> {
    // `protect_handler` deliberately executes protected commands from an
    // async Tokio task after verifying the subscription. OAuth discovery uses
    // reqwest's blocking client (metadata + RFC 7591 registration), so doing
    // that work directly here can deadlock/stall the async worker before the
    // browser is ever opened. Keep every blocking part on Tokio's blocking
    // pool, exactly as the account network commands already do.
    let start_provider_id = provider_id.clone();
    let request =
        tauri::async_runtime::spawn_blocking(move || oauth_session::start(&start_provider_id))
            .await
            .map_err(|cause| format!("Could not prepare the {provider_id} sign-in: {cause}"))??;

    let open_app = app.clone();
    let authorization_url = request.authorization_url.clone();
    let open_result = tauri::async_runtime::spawn_blocking(move || {
        open_oauth_browser(&open_app, &authorization_url)
    })
    .await
    .map_err(|cause| format!("Could not launch the {provider_id} sign-in page: {cause}"))?;

    if let Err(cause) = open_result {
        oauth_session::cancel(&provider_id);
        return Err(format!(
            "Could not open the {provider_id} sign-in page: {cause}"
        ));
    }
    Ok(request)
}

/// Reopens only the URL belonging to this provider's currently pending OAuth
/// flow. The renderer never supplies an arbitrary URL here.
#[tauri::command]
async fn reopen_provider_oauth(app: AppHandle, provider_id: String) -> Result<(), String> {
    let Some(oauth_session::OAuthFlowStatus::Pending {
        authorization_url, ..
    }) = oauth_session::status(&provider_id)
    else {
        return Err(format!(
            "There is no pending {provider_id} sign-in to reopen. Start it again."
        ));
    };
    let open_provider_id = provider_id.clone();
    tauri::async_runtime::spawn_blocking(move || open_oauth_browser(&app, &authorization_url))
        .await
        .map_err(|cause| format!("Could not launch the {open_provider_id} sign-in page: {cause}"))?
        .map_err(|cause| format!("Could not reopen the {provider_id} sign-in page: {cause}"))
}

/// Opens a provider authorization page and, on macOS, waits for LaunchServices
/// to confirm the handoff. `tauri-plugin-opener` intentionally launches
/// `/usr/bin/open` detached on macOS, which can report success as soon as the
/// process is spawned even if LaunchServices then rejects the URL. That is the
/// exact failure mode that left the Plugins screen saying a browser opened when
/// none appeared. Other desktop platforms keep using Tauri's native opener.
fn open_oauth_browser(_app: &AppHandle, url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "the provider returned an invalid URL")?;
    if parsed.scheme() != "https" {
        return Err("the provider returned a non-HTTPS authorization URL".to_string());
    }

    #[cfg(target_os = "macos")]
    {
        let status = Command::new("/usr/bin/open")
            .arg("--")
            .arg(url)
            .status()
            .map_err(|cause| format!("macOS could not launch the default browser: {cause}"))?;
        if status.success() {
            return Ok(());
        }
        return Err(format!(
            "macOS rejected the browser handoff (exit status {status})"
        ));
    }

    #[cfg(not(target_os = "macos"))]
    {
        _app.opener()
            .open_url(url, None::<&str>)
            .map_err(|cause| format!("the default browser could not be opened: {cause}"))
    }
}

/// The current state of a provider's OAuth flow: pending, completed, failed,
/// or none. Metadata only — never a token.
#[tauri::command]
fn provider_oauth_status(provider_id: String) -> Option<oauth_session::OAuthFlowStatus> {
    oauth_session::status(&provider_id)
}

/// Cancels a pending authorization. Nothing was stored.
#[tauri::command]
fn cancel_provider_oauth(provider_id: String) {
    oauth_session::cancel(&provider_id)
}

/// Exchanges the stored refresh token for a fresh access token.
#[tauri::command]
fn refresh_provider_connection(
    provider_id: String,
) -> Result<oauth_session::OAuthFlowStatus, String> {
    oauth_session::refresh(&provider_id)
}

/* --- the tool registry --- */

/// Every connected provider's availability to this runtime. The registry's
/// answer is derived from real connection state at call time.
#[tauri::command]
async fn agent_tool_statuses(runtime_id: String) -> Vec<tools::ProviderToolStatus> {
    tauri::async_runtime::spawn_blocking(move || tools::provider_statuses(&runtime_id))
        .await
        .unwrap_or_default()
}

/// Returns the plugins that were actually prepared for this runtime's MCP
/// launch. Unlike the Plugins screen's connection records, this excludes a
/// connection whose endpoint, credential, or runtime config could not be
/// assembled.
#[tauri::command]
async fn agent_plugin_ids(runtime_id: String) -> Vec<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut ids = computer_use::injected_provider_ids(
            &runtime_id,
            computer_use::ComputerUseOrigin::LocalAgentMode,
        );
        for id in simulator_manager::injected_provider_ids(&runtime_id) {
            if !ids.iter().any(|existing| existing == &id) {
                ids.push(id);
            }
        }
        ids
    })
    .await
    .unwrap_or_default()
}

/// Discovers the real tools of every provider this runtime may use by asking
/// each server its `tools/list`. Network calls; may take a few seconds.
#[tauri::command]
async fn available_agent_tools(runtime_id: String) -> Result<Vec<tools::AgentTool>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let results = tools::discover_agent_tools(&runtime_id);
        let mut all = Vec::new();
        let mut failures = Vec::new();
        for result in results {
            match result {
                Ok(tools) => all.extend(tools),
                Err(error) => failures.push(error),
            }
        }
        all.extend(simulator_manager::host_tools());
        if all.is_empty() && !failures.is_empty() {
            return Err(failures.join("; "));
        }
        // Partial discovery still serves what it found; failures surface as the
        // per-provider statuses above rather than discarding good tools.
        Ok(all)
    })
    .await
    .map_err(|error| format!("Agent tool discovery did not complete: {error}"))?
}

/// Executes one real tool call through the provider's MCP server.
#[tauri::command]
fn execute_agent_tool(
    runtime_id: String,
    provider_id: String,
    tool_name: String,
    arguments: serde_json::Value,
) -> tools::ToolCallOutcome {
    tools::execute_agent_tool(&runtime_id, &provider_id, &tool_name, arguments)
}

#[tauri::command]
fn connect_custom_plugin(
    display_name: String,
    summary: String,
    transport_kind: String,
    endpoint: Option<String>,
    command: Option<Vec<String>>,
    header_name: Option<String>,
    secret: Option<String>,
) -> Result<plugins::PluginsView, String> {
    let transport = match transport_kind.as_str() {
        "remote" => crate::plugins::PluginTransport::Remote {
            url: endpoint.unwrap_or_default(),
        },
        "stdio" => crate::plugins::PluginTransport::Stdio {
            command: command.unwrap_or_default(),
        },
        other => return Err(format!("`{other}` is not a plugin transport.")),
    };
    plugins::connect_custom(crate::plugins::CustomPluginInput {
        display_name,
        summary,
        transport,
        header_name,
        secret,
    })
}

/// The recorded root of a project, by id.
///
/// Every editor command goes through this rather than accepting a folder from
/// the renderer, so the jail is anchored to a project FlagForge AI itself
/// recorded — not to whatever path a message happened to carry.
fn project_root(app: &AppHandle, project_id: &str) -> Result<PathBuf, String> {
    let workspace = load_workspace(app)?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .ok_or_else(|| "That project is not in this workspace.".to_string())?;
    files::root_of(Path::new(&project.canonical_path))
}

#[tauri::command]
fn list_project_directory(
    app: AppHandle,
    project_id: String,
    path: String,
) -> Result<files::DirectoryListing, String> {
    files::list_directory(&project_root(&app, &project_id)?, &path)
}

#[tauri::command]
fn read_project_file(
    app: AppHandle,
    project_id: String,
    path: String,
) -> Result<files::FileContent, String> {
    files::read_file(&project_root(&app, &project_id)?, &path)
}

#[tauri::command]
fn write_project_file(
    app: AppHandle,
    project_id: String,
    path: String,
    text: String,
    expected_modified_at: Option<u64>,
    expected_revision: String,
) -> Result<files::FileContent, String> {
    files::write_file_revision(
        &project_root(&app, &project_id)?,
        &path,
        &text,
        expected_modified_at,
        Some(&expected_revision),
    )
}

#[tauri::command]
fn create_project_entry(
    app: AppHandle,
    project_id: String,
    path: String,
    kind: files::EntryKind,
) -> Result<String, String> {
    files::create_entry(&project_root(&app, &project_id)?, &path, kind)
}

/// Copies a file the user picked into the project's attachments folder.
///
/// The source path comes from the OS picker — the user chose it in a native
/// dialog, which is the consent that matters — and only its final name is used
/// when building the destination inside the project.
#[tauri::command]
fn attach_project_file(
    app: AppHandle,
    project_id: String,
    source: String,
) -> Result<String, String> {
    let source = app
        .state::<file_access::FileGrants>()
        .authorize(Path::new(&source))?;
    files::attach_file(&project_root(&app, &project_id)?, &source)
}

#[tauri::command]
async fn pick_attachment(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(selected) = app.dialog().file().blocking_pick_file() else {
            return Ok(None);
        };
        let path = selected
            .into_path()
            .map_err(|_| "That file has no local path.")?;
        let canonical = app.state::<file_access::FileGrants>().grant(&path)?;
        app.asset_protocol_scope()
            .allow_file(&canonical)
            .map_err(|_| "Could not authorize the preview.")?;
        Ok(Some(canonical.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|_| "The file picker did not complete.".to_string())?
}

#[tauri::command]
fn authorize_media_source(app: AppHandle, source: String) -> Result<String, String> {
    let path = file_access::canonical_file(Path::new(&source))?;
    let selected = app
        .state::<file_access::FileGrants>()
        .authorize(&path)
        .is_ok();
    let in_project = load_workspace(&app)?.projects.iter().any(|project| {
        files::root_of(Path::new(&project.canonical_path)).is_ok_and(|root| path.starts_with(root))
    });
    let extension = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !selected
        && (!in_project
            || !matches!(
                extension.as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "mp4" | "webm" | "mov"
            ))
    {
        return Err("That media file is outside an authorized project.".into());
    }
    app.asset_protocol_scope()
        .allow_file(&path)
        .map_err(|_| "Could not authorize the preview.")?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
fn rename_project_entry(
    app: AppHandle,
    project_id: String,
    from: String,
    to: String,
) -> Result<String, String> {
    files::rename_entry(&project_root(&app, &project_id)?, &from, &to)
}

#[tauri::command]
fn delete_project_entry(app: AppHandle, project_id: String, path: String) -> Result<(), String> {
    files::delete_entry(&project_root(&app, &project_id)?, &path)
}

// --- Built-in browser ------------------------------------------------------
//
// The renderer supplies an address and a rectangle. It cannot reach the page's
// contents through these: reading the page happens in `browser.rs`, through one
// fixed expression, and what comes back is parsed as untrusted text.

#[tauri::command]
fn open_browser_view(
    app: AppHandle,
    url: String,
    bounds: browser::ViewBounds,
    tab_id: Option<String>,
    navigate: Option<bool>,
) -> Result<(), String> {
    browser::show(
        &app,
        &url,
        &bounds,
        tab_id.as_deref(),
        navigate.unwrap_or(true),
    )
}

#[tauri::command]
fn move_browser_view(app: AppHandle, bounds: browser::ViewBounds) -> Result<(), String> {
    browser::position(&app, &bounds)
}

#[tauri::command]
fn hide_browser_view(app: AppHandle) -> Result<(), String> {
    browser::conceal(&app)
}

#[tauri::command]
fn close_browser_view(app: AppHandle, tab_id: Option<String>) -> Result<(), String> {
    browser::close(&app, tab_id.as_deref())
}

/// Back, forward and reload. A fixed set of expressions, never renderer text.
#[tauri::command]
fn browser_history(app: AppHandle, action: String) -> Result<(), String> {
    let script = match action.as_str() {
        "back" => "history.back()",
        "forward" => "history.forward()",
        "reload" => "location.reload()",
        _ => return Err("That is not a browser action.".to_string()),
    };
    browser::run_script(&app, script)
}

#[tauri::command]
fn set_design_picker(app: AppHandle, enabled: bool) -> Result<(), String> {
    browser::set_picker(&app, enabled)
}

#[tauri::command]
async fn take_design_selection(app: AppHandle) -> Result<Option<browser::DesignSelection>, String> {
    // The page is asked on a blocking thread: the poll waits for an answer,
    // and the UI thread must not be the one waiting.
    tauri::async_runtime::spawn_blocking(move || browser::take_selection(&app))
        .await
        .map_err(|error| format!("The page could not be read: {error}"))?
}

/* --- stack tasks: one prompt, one worktree, one branch --- */

const STACK_TASK_EVENT: &str = "stack-task-update";

fn emit_stack_task(app: &AppHandle, record: &stack::StackTaskRecord) {
    let _ = app.emit(STACK_TASK_EVENT, record.clone());
}

/// Everything the task surface shows for one project: the attempts themselves,
/// plus whatever leftovers a crash stranded on disk.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct StackState {
    tasks: Vec<stack::StackTaskRecord>,
    orphan_worktrees: Vec<String>,
    orphan_branches: Vec<String>,
    warnings: Vec<String>,
    /// The configured gate check names, in the order they run. Empty means no
    /// gate: accept stays open and the surface says so.
    gate_names: Vec<String>,
}

fn stack_project(app: &AppHandle, project_id: &str) -> Result<ProjectRecord, String> {
    load_workspace(app)?
        .projects
        .iter()
        .find(|project| project.id == project_id)
        .cloned()
        .ok_or_else(|| "That project is not in this workspace.".to_string())
}

fn stack_tasks_for(
    app: &AppHandle,
    project_id: &str,
) -> Result<Vec<stack::StackTaskRecord>, String> {
    Ok(load_workspace(app)?
        .stack_tasks
        .into_iter()
        .filter(|task| task.project_id == project_id)
        .collect())
}

fn save_stack_task(app: &AppHandle, record: &stack::StackTaskRecord) -> Result<(), String> {
    with_workspace(app, |workspace| {
        match workspace
            .stack_tasks
            .iter_mut()
            .find(|task| task.id == record.id)
        {
            Some(task) => *task = record.clone(),
            None => workspace.stack_tasks.push(record.clone()),
        }
        Ok(())
    })?;
    emit_stack_task(app, record);
    Ok(())
}

/// The tasks, the config warnings, and a read-only reconcile of leftovers.
/// Called when a workspace opens — this is the "app start" reconciliation, run
/// per project because a worktree only means something beside its repository.
#[tauri::command]
fn stack_state(app: AppHandle, project_id: String) -> Result<StackState, String> {
    let project = stack_project(&app, &project_id)?;
    let tasks = stack_tasks_for(&app, &project_id)?;
    match stack::repository(Path::new(&project.canonical_path)) {
        Ok(repo) => {
            let (config, mut warnings) = stack::load_config(&repo);
            warnings.extend(stack::repository_notes(&repo));
            // Automation worktrees share `.proofstack/wt`; shielded here so
            // the stack surface never reports — or cleans — them as orphans.
            let mut guarded = tasks.clone();
            guarded.extend(automation_scan_guards(&app, &project_id));
            let reconcile = stack::scan(&repo, &guarded);
            Ok(StackState {
                tasks,
                orphan_worktrees: reconcile.orphan_worktrees,
                orphan_branches: reconcile.orphan_branches,
                warnings,
                gate_names: config.gate.iter().map(|(name, _)| name.clone()).collect(),
            })
        }
        // A project without Git still lists its records; it just cannot
        // reconcile or start anything, and the warning says why.
        Err(error) => Ok(StackState {
            tasks,
            orphan_worktrees: Vec::new(),
            orphan_branches: Vec::new(),
            warnings: vec![error],
            gate_names: Vec::new(),
        }),
    }
}

/// Creates the worktree, prepares it, and starts the agent inside it.
///
/// The prepare can legitimately take minutes (a package install), so the
/// record is persisted `Preparing` first and updated as phases pass — the
/// event stream keeps the pane honest while this call is still running.
// The parameter list is the invoke contract, as for `start_runtime_session`.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
async fn start_stack_task(
    app: AppHandle,
    project_id: String,
    workspace_configuration_id: String,
    terminal_configuration_id: String,
    runtime_id: String,
    prompt: String,
    columns: u16,
    rows: u16,
) -> Result<stack::StackTaskRecord, String> {
    tauri::async_runtime::spawn_blocking(move || {
        launch_stack_task(
            &app,
            &project_id,
            &workspace_configuration_id,
            &terminal_configuration_id,
            &runtime_id,
            &prompt,
            columns,
            rows,
            None,
        )
    })
    .await
    .map_err(|error| format!("The task could not be started: {error}"))?
}

/// One attempt, end to end: record, worktree, prepare, spawn. Also each race
/// candidate — a race is only this, run N times with one shared race id.
#[allow(clippy::too_many_arguments)]
fn launch_stack_task(
    app: &AppHandle,
    project_id: &str,
    workspace_configuration_id: &str,
    terminal_configuration_id: &str,
    runtime_id: &str,
    prompt: &str,
    columns: u16,
    rows: u16,
    race_id: Option<String>,
) -> Result<stack::StackTaskRecord, String> {
    {
        let prompt = task::validate_prompt(prompt, true)?;
        let workspace = load_workspace(app)?;
        ensure_workspace_execution_allowed(&workspace, workspace_configuration_id)?;
        let maximum = workspace_capacity(app, workspace_configuration_id)?;
        let project = stack_project(app, project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        let (config, _) = stack::load_config(&repo);
        stack::ensure_excluded(&repo)?;
        let base_commit = stack::resolve_base(&repo, &config)?;

        let id = store::unique_id("stk");
        // Allocation and persistence in one workspace transaction: two race
        // candidates preparing in parallel must never probe the same port
        // between each other's read and write.
        let mut record = with_workspace(app, |workspace| {
            let taken: Vec<u16> = workspace
                .stack_tasks
                .iter()
                .filter(|task| {
                    task.project_id == project_id
                        && task.status != stack::StackTaskStatus::Discarded
                })
                .filter_map(|task| task.port)
                .collect();
            let port = stack::allocate_port(config.port_range, &taken);
            let record = stack::StackTaskRecord {
                id: id.clone(),
                project_id: project_id.to_string(),
                workspace_configuration_id: workspace_configuration_id.to_string(),
                terminal_configuration_id: terminal_configuration_id.to_string(),
                prompt: prompt.clone(),
                runtime_id: runtime_id.to_string(),
                worktree_path: stack::worktree_path(&repo, &id)
                    .to_string_lossy()
                    .into_owned(),
                branch: stack::branch_name(&id),
                base_commit: base_commit.clone(),
                port,
                status: stack::StackTaskStatus::Preparing,
                created_at: store::now_millis(),
                prepared_ms: None,
                setup_summary: None,
                setup_evidence: None,
                snapshot_commit: None,
                merge_commit: None,
                gate: None,
                gate_override: None,
                race_id: race_id.clone(),
                session_id: None,
            };
            workspace.stack_tasks.push(record.clone());
            Ok(record)
        })?;
        emit_stack_task(app, &record);

        let fail = |app: &AppHandle, mut record: stack::StackTaskRecord, summary: String| {
            record.status = stack::StackTaskStatus::Failed;
            record.setup_summary = Some(summary.clone());
            let _ = save_stack_task(app, &record);
            Err::<stack::StackTaskRecord, String>(summary)
        };

        let started = std::time::Instant::now();
        let worktree = match stack::create_worktree(&repo, &id, &base_commit) {
            Ok(worktree) => worktree,
            Err(error) => return fail(app, record, error),
        };
        let outcome = stack::prepare_worktree(&repo, &worktree, &config);
        record.prepared_ms = Some(started.elapsed().as_millis() as u64);
        record.setup_summary = outcome.setup_summary.clone();
        record.setup_evidence = outcome.setup_evidence.clone();
        if outcome.setup_failed {
            // The worktree stays for inspection; Failed is a state the pane
            // shows, with the evidence, and Discard is one click away.
            record.status = stack::StackTaskStatus::Failed;
            save_stack_task(app, &record)?;
            return Ok(record);
        }

        let plan = match session::plan_launch(
            &project.id,
            Some(&record.worktree_path),
            runtime_id,
            &runtime::detect_one,
            &|path| validate_project_path(path),
            &[],
            // A task owns its worktree; a pane's chosen directory never moves it.
            None,
        ) {
            Ok(plan) => plan,
            Err(error) => return fail(app, record, error),
        };
        let request = session::SessionRequest {
            task_id: Some(record.id.clone()),
            agent_role: records::AgentRole::Builder,
            workspace_configuration_id: Some(workspace_configuration_id.to_string()),
            terminal_configuration_id: Some(terminal_configuration_id.to_string()),
            columns,
            rows,
            maximum_concurrent: maximum,
            extra_environment: match record.port {
                Some(port) => vec![("PROOFSTACK_PORT".to_string(), port.to_string())],
                None => Vec::new(),
            },
            ..Default::default()
        };
        let outcome = {
            // The same start/delete race every launcher guards against, held
            // only around the spawn — never around a minutes-long prepare.
            let _lifecycle = SWARM_LIFECYCLE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            session_manager(app).start_session(&plan, request, session_events(app))
        };
        match outcome {
            Ok(session) => {
                record.status = stack::StackTaskStatus::Running;
                record.session_id = Some(session.id);
                save_stack_task(app, &record)?;
                Ok(record)
            }
            Err(error) => fail(app, record, error),
        }
    }
}

fn stack_task_record(app: &AppHandle, task_id: &str) -> Result<stack::StackTaskRecord, String> {
    load_workspace(app)?
        .stack_tasks
        .into_iter()
        .find(|task| task.id == task_id)
        .ok_or_else(|| "That task is no longer recorded.".to_string())
}

/// The attempt's linear history: every commit since its base, newest first.
#[tauri::command]
async fn stack_history(app: AppHandle, task_id: String) -> Result<stack::StackHistory, String> {
    tauri::async_runtime::spawn_blocking(move || {
        stack::history(&stack_task_record(&app, &task_id)?)
    })
    .await
    .map_err(|error| format!("The history could not be read: {error}"))?
}

/// Stamps the worktree's current state as a checkpoint, labeled by the user.
#[tauri::command]
async fn checkpoint_stack_task(
    app: AppHandle,
    task_id: String,
    label: String,
) -> Result<stack::StackHistory, String> {
    tauri::async_runtime::spawn_blocking(move || {
        stack::checkpoint(&stack_task_record(&app, &task_id)?, &label)
    })
    .await
    .map_err(|error| format!("The checkpoint could not be made: {error}"))?
}

/// Returns the attempt to an earlier checkpoint. The state being left is
/// checkpointed first, so a rewind can itself be rewound.
#[tauri::command]
async fn rewind_stack_task(
    app: AppHandle,
    task_id: String,
    commit: String,
) -> Result<stack::StackHistory, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let record = stack_task_record(&app, &task_id)?;
        let project = stack_project(&app, &record.project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        stack::rewind(&repo, &record, &commit)
    })
    .await
    .map_err(|error| format!("The rewind could not run: {error}"))?
}

const STACK_GATE_EVENT: &str = "stack-gate-update";

/// Runs the configured gate inside the attempt's worktree, streaming the
/// growing result as events. Long-running by design: the invoke resolves when
/// the last check does, and the events keep the surface honest meanwhile.
#[tauri::command]
async fn run_stack_gate(app: AppHandle, task_id: String) -> Result<stack::StackGateResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut record = stack_task_record(&app, &task_id)?;
        match record.status {
            stack::StackTaskStatus::Discarded | stack::StackTaskStatus::Merged => {
                return Err("This attempt is closed, so there is nothing to verify.".to_string());
            }
            stack::StackTaskStatus::Gated => {
                return Err("The gate is already running for this attempt.".to_string());
            }
            _ => {}
        }
        let project = stack_project(&app, &record.project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        let (config, _) = stack::load_config(&repo);
        let log_root = app_data_file(&app, "stack-gates")?;

        let resting = record.status;
        record.status = stack::StackTaskStatus::Gated;
        save_stack_task(&app, &record)?;

        let emitter = app.clone();
        let outcome = stack::run_gate(&record, &config, &log_root, &|result| {
            let _ = emitter.emit(STACK_GATE_EVENT, result.clone());
        });
        match outcome {
            Ok(result) => {
                record.gate = Some(result.clone());
                record.status = if result.passed {
                    stack::StackTaskStatus::Passed
                } else {
                    stack::StackTaskStatus::Failed
                };
                save_stack_task(&app, &record)?;
                Ok(result)
            }
            Err(error) => {
                // The gate never ran; the attempt is what it was before.
                record.status = resting;
                save_stack_task(&app, &record)?;
                Err(error)
            }
        }
    })
    .await
    .map_err(|error| format!("The gate could not run: {error}"))?
}

/// The attempt's full diff against its base — committed, uncommitted and
/// untracked alike. Read-only.
#[tauri::command]
async fn stack_diff(app: AppHandle, task_id: String) -> Result<stack::StackDiff, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let record = load_workspace(&app)?
            .stack_tasks
            .into_iter()
            .find(|task| task.id == task_id)
            .ok_or_else(|| "That task is no longer recorded.".to_string())?;
        if record.status == stack::StackTaskStatus::Discarded {
            return Err("This attempt was discarded.".to_string());
        }
        stack::diff(&record)
    })
    .await
    .map_err(|error| format!("The diff could not be read: {error}"))?
}

/// Lands the attempt on the default branch, then removes its worktree and
/// branch. The agent's session is stopped first — its directory is about to go.
#[tauri::command]
async fn accept_stack_task(
    app: AppHandle,
    task_id: String,
    accept_override: Option<bool>,
) -> Result<stack::StackTaskRecord, String> {
    let accept_override = accept_override.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        accept_stack_task_inner(&app, &task_id, accept_override)
    })
    .await
    .map_err(|error| format!("The attempt could not be accepted: {error}"))?
}

fn accept_stack_task_inner(
    app: &AppHandle,
    task_id: &str,
    accept_override: bool,
) -> Result<stack::StackTaskRecord, String> {
    let mut record = stack_task_record(app, task_id)?;
    match record.status {
        stack::StackTaskStatus::Merged => return Ok(record),
        stack::StackTaskStatus::Discarded => {
            return Err("This attempt was discarded, so there is nothing to accept.".to_string())
        }
        _ => {}
    }
    let project = stack_project(app, &record.project_id)?;
    let repo = stack::repository(Path::new(&project.canonical_path))?;
    let (config, _) = stack::load_config(&repo);
    let target = stack::default_branch(&repo, &config)?.ok_or_else(|| {
        "This repository has no default branch to land on. Name one in proofstack.toml under [project] default_branch.".to_string()
    })?;
    if let Some(session_id) = record.session_id.clone() {
        let manager = session_manager(app);
        if manager.get_session(&session_id).is_some() {
            let _ = manager.stop_session(&session_id, &session_events(app));
        }
    }
    let gate_required = !config.gate.is_empty();
    let merged = stack::accept(&repo, &record, &target, gate_required, accept_override)?;
    if gate_required && accept_override {
        // The plan's requirement: an override is deliberate and on record.
        let gate_said = match &record.gate {
            Some(gate) if gate.passed => "the gate had passed for an older state",
            Some(_) => "the gate had failed",
            None => "the gate had not been run",
        };
        record.gate_override = Some(format!(
            "Accepted anyway at {} — {gate_said}.",
            store::now_millis()
        ));
    }
    record.status = stack::StackTaskStatus::Merged;
    record.merge_commit = Some(merged);
    save_stack_task(app, &record)?;
    Ok(record)
}

/// Ends the attempt: content snapshotted, worktree and branch removed. The
/// record keeps the snapshot commit, which is what makes this undoable.
#[tauri::command]
async fn discard_stack_task(
    app: AppHandle,
    task_id: String,
) -> Result<stack::StackTaskRecord, String> {
    tauri::async_runtime::spawn_blocking(move || discard_stack_task_inner(&app, &task_id))
        .await
        .map_err(|error| format!("The task could not be discarded: {error}"))?
}

fn discard_stack_task_inner(
    app: &AppHandle,
    task_id: &str,
) -> Result<stack::StackTaskRecord, String> {
    let mut record = stack_task_record(app, task_id)?;
    if record.status == stack::StackTaskStatus::Discarded {
        return Ok(record);
    }
    if let Some(session_id) = record.session_id.clone() {
        let manager = session_manager(app);
        if manager.get_session(&session_id).is_some() {
            let _ = manager.stop_session(&session_id, &session_events(app));
        }
    }
    let project = stack_project(app, &record.project_id)?;
    let repo = stack::repository(Path::new(&project.canonical_path))?;
    record.snapshot_commit = stack::discard(&repo, &record)?;
    record.status = stack::StackTaskStatus::Discarded;
    save_stack_task(app, &record)?;
    Ok(record)
}

/// One prompt fanned out to several panes at once, each candidate a full
/// stack task in its own worktree on its own branch and port. Prepared in
/// parallel: waiting for three installs one after another is the product
/// failing at its own demo.
#[tauri::command]
async fn start_stack_race(
    app: AppHandle,
    project_id: String,
    workspace_configuration_id: String,
    candidates: Vec<StackRaceCandidate>,
    prompt: String,
    columns: u16,
    rows: u16,
) -> Result<Vec<stack::StackTaskRecord>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if candidates.len() < 2 {
            return Err("A race needs at least two candidates.".to_string());
        }
        if candidates.len() > 8 {
            return Err("A race is at most eight candidates.".to_string());
        }
        let mut seen = std::collections::BTreeSet::new();
        for candidate in &candidates {
            if !seen.insert(candidate.terminal_configuration_id.clone()) {
                return Err("Each candidate needs its own pane.".to_string());
            }
        }
        let race_id = store::unique_id("race");
        let handles: Vec<_> = candidates
            .into_iter()
            .map(|candidate| {
                let app = app.clone();
                let project_id = project_id.clone();
                let workspace_configuration_id = workspace_configuration_id.clone();
                let prompt = prompt.clone();
                let race_id = race_id.clone();
                std::thread::spawn(move || {
                    launch_stack_task(
                        &app,
                        &project_id,
                        &workspace_configuration_id,
                        &candidate.terminal_configuration_id,
                        &candidate.runtime_id,
                        &prompt,
                        columns,
                        rows,
                        Some(race_id),
                    )
                })
            })
            .collect();
        let mut records = Vec::new();
        let mut failures = Vec::new();
        for handle in handles {
            match handle.join() {
                Ok(Ok(record)) => records.push(record),
                Ok(Err(error)) => failures.push(error),
                Err(_) => failures.push("A candidate's start did not finish.".to_string()),
            }
        }
        if records.is_empty() {
            return Err(failures
                .first()
                .cloned()
                .unwrap_or_else(|| "No candidate could start.".to_string()));
        }
        // Partial starts are a visible state, not a rollback: failed
        // candidates sit in their panes saying exactly what went wrong.
        Ok(records)
    })
    .await
    .map_err(|error| format!("The race could not be started: {error}"))?
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StackRaceCandidate {
    terminal_configuration_id: String,
    runtime_id: String,
}

const STACK_QUEUE_EVENT: &str = "stack-queue-update";

/// One attempt's place in the queue and what became of it.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct StackQueueItem {
    task_id: String,
    /// `waiting` | `rebasing` | `verifying` | `merging` | `merged` | `blocked`
    /// | `skipped`.
    state: String,
    detail: String,
    merge_commit: Option<String>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct StackQueueRun {
    items: Vec<StackQueueItem>,
    /// True once something stopped the queue. Everything after it is skipped.
    halted: bool,
    finished: bool,
}

/// Merges several attempts one after another, re-verifying each against what
/// the ones before it actually landed.
///
/// Each diff passing alone says nothing about them passing together — that is
/// the failure this exists to catch. Every item is replayed onto the current
/// default branch, put through the gate *there*, and only then merged. The
/// first failure halts the queue: everything behind it stays queued and
/// untouched rather than piling onto a broken default branch.
#[tauri::command]
async fn run_stack_queue(app: AppHandle, task_ids: Vec<String>) -> Result<StackQueueRun, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if task_ids.is_empty() {
            return Err("Nothing is queued.".to_string());
        }
        let mut seen = std::collections::BTreeSet::new();
        for id in &task_ids {
            if !seen.insert(id.clone()) {
                return Err("An attempt cannot be queued twice.".to_string());
            }
        }

        let mut run = StackQueueRun {
            items: task_ids
                .iter()
                .map(|task_id| StackQueueItem {
                    task_id: task_id.clone(),
                    state: "waiting".to_string(),
                    detail: String::new(),
                    merge_commit: None,
                })
                .collect(),
            halted: false,
            finished: false,
        };
        let publish = |run: &StackQueueRun| {
            let _ = app.emit(STACK_QUEUE_EVENT, run.clone());
        };
        publish(&run);

        for (index, queued_id) in task_ids.iter().enumerate() {
            let task_id = queued_id.clone();
            let step = |run: &mut StackQueueRun, state: &str, detail: &str| {
                run.items[index].state = state.to_string();
                run.items[index].detail = detail.to_string();
                publish(run);
            };

            let halt = |run: &mut StackQueueRun, index: usize, detail: String| {
                run.items[index].state = "blocked".to_string();
                run.items[index].detail = detail;
                for later in run.items.iter_mut().skip(index + 1) {
                    later.state = "skipped".to_string();
                    later.detail =
                        "Queued behind an attempt that stopped the queue.".to_string();
                }
                run.halted = true;
                run.finished = true;
                publish(run);
            };

            let record = match stack_task_record(&app, &task_id) {
                Ok(record) => record,
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            };
            if record.status == stack::StackTaskStatus::Merged {
                step(&mut run, "merged", "Already landed.");
                continue;
            }
            if record.status == stack::StackTaskStatus::Discarded {
                halt(
                    &mut run,
                    index,
                    "This attempt was discarded, so it cannot be merged.".to_string(),
                );
                return Ok(run);
            }

            let project = match stack_project(&app, &record.project_id) {
                Ok(project) => project,
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            };
            let repo = match stack::repository(Path::new(&project.canonical_path)) {
                Ok(repo) => repo,
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            };
            let (config, _) = stack::load_config(&repo);
            let target = match stack::default_branch(&repo, &config) {
                Ok(Some(target)) => target,
                Ok(None) => {
                    halt(
                        &mut run,
                        index,
                        "This repository has no default branch to land on.".to_string(),
                    );
                    return Ok(run);
                }
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            };
            let target_commit = match worktrees::git_ok(
                &repo,
                &["rev-parse", "--verify", &format!("refs/heads/{target}")],
                "read the default branch",
            ) {
                Ok(commit) => commit,
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            };

            // 1. Replay onto whatever the earlier items just landed.
            step(&mut run, "rebasing", &format!("Replaying onto {target}."));
            let mut record = record;
            match stack::rebase_onto(&mut record, &target_commit) {
                Ok(_) => {
                    // The attempt now sits on the current default branch, and
                    // its base moved with it: that is what its diff and gate
                    // are measured against from here.
                    if let Err(error) = save_stack_task(&app, &record) {
                        halt(&mut run, index, error);
                        return Ok(run);
                    }
                }
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            }

            // 2. Verify it *here*, on top of the others' work.
            if !config.gate.is_empty() {
                step(&mut run, "verifying", "Running the gate on the rebase.");
                let log_root = match app_data_file(&app, "stack-gates") {
                    Ok(root) => root,
                    Err(error) => {
                        halt(&mut run, index, error);
                        return Ok(run);
                    }
                };
                record.status = stack::StackTaskStatus::Gated;
                let _ = save_stack_task(&app, &record);
                let emitter = app.clone();
                match stack::run_gate(&record, &config, &log_root, &|result| {
                    let _ = emitter.emit(STACK_GATE_EVENT, result.clone());
                }) {
                    Ok(result) => {
                        let passed = result.passed;
                        record.gate = Some(result);
                        record.status = if passed {
                            stack::StackTaskStatus::Passed
                        } else {
                            stack::StackTaskStatus::Failed
                        };
                        let _ = save_stack_task(&app, &record);
                        if !passed {
                            halt(
                                &mut run,
                                index,
                                "The gate failed once this attempt was replayed on the default branch. Alone it passed; together it does not.".to_string(),
                            );
                            return Ok(run);
                        }
                    }
                    Err(error) => {
                        record.status = stack::StackTaskStatus::Idle;
                        let _ = save_stack_task(&app, &record);
                        halt(&mut run, index, error);
                        return Ok(run);
                    }
                }
            }

            // 3. Land it. Never overridden: a queue is the unattended path.
            step(&mut run, "merging", "Landing it.");
            match accept_stack_task_inner(&app, &task_id, false) {
                Ok(landed) => {
                    run.items[index].state = "merged".to_string();
                    run.items[index].detail = "Landed.".to_string();
                    run.items[index].merge_commit = landed.merge_commit.clone();
                    publish(&run);
                }
                Err(error) => {
                    halt(&mut run, index, error);
                    return Ok(run);
                }
            }
        }

        run.finished = true;
        publish(&run);
        Ok(run)
    })
    .await
    .map_err(|error| format!("The queue could not run: {error}"))?
}

/// Pick one: the winner lands under the same gate rules as any accept, and
/// every other candidate is discarded — snapshotted first, so even losers can
/// be brought back.
#[tauri::command]
async fn finish_stack_race(
    app: AppHandle,
    race_id: String,
    winner_task_id: String,
    accept_override: Option<bool>,
) -> Result<Vec<stack::StackTaskRecord>, String> {
    let accept_override = accept_override.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || {
        let candidates: Vec<stack::StackTaskRecord> = load_workspace(&app)?
            .stack_tasks
            .into_iter()
            .filter(|task| task.race_id.as_deref() == Some(race_id.as_str()))
            .collect();
        if !candidates.iter().any(|task| task.id == winner_task_id) {
            return Err("That attempt is not one of this race's candidates.".to_string());
        }
        let mut updated = vec![accept_stack_task_inner(
            &app,
            &winner_task_id,
            accept_override,
        )?];
        for candidate in candidates {
            if candidate.id == winner_task_id
                || candidate.status == stack::StackTaskStatus::Discarded
                || candidate.status == stack::StackTaskStatus::Merged
            {
                continue;
            }
            // A loser that will not discard stays visible in its pane rather
            // than failing the whole finish: the winner has already landed.
            match discard_stack_task_inner(&app, &candidate.id) {
                Ok(record) => updated.push(record),
                Err(_) => updated.push(candidate),
            }
        }
        Ok(updated)
    })
    .await
    .map_err(|error| format!("The race could not be finished: {error}"))?
}

/// Undoes a discard: branch and checkout return at the snapshot, and the
/// gitignored files are prepared again. The agent is not restarted.
#[tauri::command]
async fn restore_stack_task(
    app: AppHandle,
    task_id: String,
) -> Result<stack::StackTaskRecord, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut record = load_workspace(&app)?
            .stack_tasks
            .into_iter()
            .find(|task| task.id == task_id)
            .ok_or_else(|| "That task is no longer recorded.".to_string())?;
        if record.status != stack::StackTaskStatus::Discarded {
            return Ok(record);
        }
        let project = stack_project(&app, &record.project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        stack::restore(&repo, &record)?;
        let (config, _) = stack::load_config(&repo);
        let outcome = stack::prepare_worktree(&repo, Path::new(&record.worktree_path), &config);
        let taken: Vec<u16> = load_workspace(&app)?
            .stack_tasks
            .iter()
            .filter(|task| {
                task.project_id == record.project_id
                    && task.id != record.id
                    && task.status != stack::StackTaskStatus::Discarded
            })
            .filter_map(|task| task.port)
            .collect();
        record.port = stack::allocate_port(config.port_range, &taken);
        record.session_id = None;
        record.setup_summary = outcome.setup_summary.clone();
        record.setup_evidence = outcome.setup_evidence.clone();
        record.status = if outcome.setup_failed {
            stack::StackTaskStatus::Failed
        } else {
            stack::StackTaskStatus::Idle
        };
        save_stack_task(&app, &record)?;
        Ok(record)
    })
    .await
    .map_err(|error| format!("The task could not be restored: {error}"))?
}

/// Removes every leftover `stack_state` reported. Explicitly user-invoked.
#[tauri::command]
async fn cleanup_stack_orphans(app: AppHandle, project_id: String) -> Result<StackState, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let project = stack_project(&app, &project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        let tasks = stack_tasks_for(&app, &project_id)?;
        let mut guarded = tasks.clone();
        guarded.extend(automation_scan_guards(&app, &project_id));
        let reconcile = stack::scan(&repo, &guarded);
        let mut warnings = stack::cleanup_orphans(&repo, &reconcile);
        let after = stack::scan(&repo, &guarded);
        let (config, config_warnings) = stack::load_config(&repo);
        warnings.extend(config_warnings);
        Ok(StackState {
            tasks,
            orphan_worktrees: after.orphan_worktrees,
            orphan_branches: after.orphan_branches,
            warnings,
            gate_names: config.gate.iter().map(|(name, _)| name.clone()).collect(),
        })
    })
    .await
    .map_err(|error| format!("Cleanup could not run: {error}"))?
}

/* --- automations: scheduled, verified agent runs ---
 *
 * The engine below owns a run end to end on one background thread: precheck,
 * isolated worktree, a headless agent attempt, the gate, and the ProofLoop —
 * verification failures fed back to the agent for a bounded number of
 * attempts. The renderer only reads state and presses buttons; closing every
 * window stops nothing, because nothing here depends on a window.
 */

const AUTOMATION_EVENT: &str = "automation-update";
const AUTOMATION_RUN_EVENT: &str = "automation-run-update";
const AUTOMATION_REMOVED_EVENT: &str = "automation-removed";
/// How often the scheduler looks for due automations.
const AUTOMATION_TICK_MS: u64 = 20_000;
/// How often a run checks on its agent while it works.
const AUTOMATION_POLL_MS: u64 = 500;
/// Terminal runs kept per automation. History beyond this is dropped oldest
/// first; live and awaiting-approval runs are never dropped.
const AUTOMATION_RUN_HISTORY: usize = 100;
/// The most agent-summary text one run record retains.
const AUTOMATION_SUMMARY_CHARS: usize = 4_000;

/// Run ids asked to cancel. The engine polls this between waits; the entry is
/// removed when the run reaches a terminal state, whoever won the race.
static AUTOMATION_CANCELS: Mutex<std::collections::BTreeSet<String>> =
    Mutex::new(std::collections::BTreeSet::new());
/// Set on exit so the scheduler thread stops instead of outliving the app.
static AUTOMATION_SCHEDULER_EXIT: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn automation_cancelled(run_id: &str) -> bool {
    AUTOMATION_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(run_id)
}

fn emit_automation<R: tauri::Runtime>(app: &AppHandle<R>, record: &automations::AutomationRecord) {
    let _ = app.emit(AUTOMATION_EVENT, record.clone());
}

fn emit_automation_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    run: &automations::AutomationRunRecord,
) {
    let _ = app.emit(AUTOMATION_RUN_EVENT, run.clone());
}

fn automation_record<R: tauri::Runtime>(
    app: &AppHandle<R>,
    automation_id: &str,
) -> Result<automations::AutomationRecord, String> {
    load_workspace(app)?
        .automations
        .into_iter()
        .find(|automation| automation.id == automation_id)
        .ok_or_else(|| "That automation is no longer recorded.".to_string())
}

fn automation_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    run_id: &str,
) -> Result<automations::AutomationRunRecord, String> {
    load_workspace(app)?
        .automation_runs
        .into_iter()
        .find(|run| run.id == run_id)
        .ok_or_else(|| "That run is no longer recorded.".to_string())
}

/// Persists the run's current state and tells every window about it.
fn save_automation_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    run: &automations::AutomationRunRecord,
) -> Result<(), String> {
    with_workspace(app, |workspace| {
        match workspace
            .automation_runs
            .iter_mut()
            .find(|stored| stored.id == run.id)
        {
            Some(stored) => *stored = run.clone(),
            None => workspace.automation_runs.push(run.clone()),
        }
        Ok(())
    })?;
    emit_automation_run(app, run);
    Ok(())
}

/// Bridges for `stack::scan`, so an automation's worktree and branch are never
/// reported — or force-cleaned — as orphans by the stack surfaces. Skipped and
/// discarded runs deliberately removed theirs, so they are not shielded.
fn automation_scan_guards<R: tauri::Runtime>(
    app: &AppHandle<R>,
    project_id: &str,
) -> Vec<stack::StackTaskRecord> {
    load_workspace(app)
        .map(|workspace| {
            workspace
                .automation_runs
                .iter()
                .filter(|run| {
                    run.project_id == project_id
                        && !matches!(
                            run.status,
                            automations::AutomationRunStatus::Discarded
                                | automations::AutomationRunStatus::Skipped
                        )
                })
                .map(automations::stack_record)
                .collect()
        })
        .unwrap_or_default()
}

/// Creates and persists a run, then hands it to a dedicated thread. Returns
/// the `Preparing` record immediately; everything after arrives as events.
fn start_automation_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    automation_id: &str,
    trigger: &str,
) -> Result<automations::AutomationRunRecord, String> {
    let workspace = load_workspace(app)?;
    let automation = workspace
        .automations
        .iter()
        .find(|automation| automation.id == automation_id)
        .cloned()
        .ok_or_else(|| "That automation is no longer recorded.".to_string())?;
    let project = workspace
        .projects
        .iter()
        .find(|project| project.id == automation.project_id)
        .cloned()
        .ok_or_else(|| "That automation's project is no longer recorded.".to_string())?;

    let repo = stack::repository(Path::new(&project.canonical_path))?;
    let (config, _) = stack::load_config(&repo);
    stack::ensure_excluded(&repo)?;
    let base_commit = stack::resolve_base(&repo, &config)?;

    let id = store::unique_id("arun");
    let now = store::now_millis();
    let mut run = automations::AutomationRunRecord {
        id: id.clone(),
        automation_id: automation.id.clone(),
        project_id: project.id.clone(),
        trigger: trigger.to_string(),
        status: automations::AutomationRunStatus::Preparing,
        attempt: 1,
        max_attempts: u32::from(automation.max_retries) + 1,
        started_at: now,
        finished_at: None,
        worktree_path: stack::worktree_path(&repo, &id)
            .to_string_lossy()
            .into_owned(),
        branch: stack::branch_name(&id),
        base_commit,
        session_id: None,
        gate: None,
        files_changed: None,
        failure_reason: None,
        agent_summary: None,
        cost_usd: None,
        snapshot_commit: None,
        merge_commit: None,
        timeline: Vec::new(),
    };
    run.push_event(
        now,
        "started",
        &format!("“{}” started ({trigger}).", automation.name),
        None,
    );

    // Creation, the one-active-run check and history pruning in a single
    // transaction: two triggers racing must never both get a run.
    let stored_automation =
        with_workspace(app, |workspace| {
            if workspace.automation_runs.iter().any(|existing| {
                existing.automation_id == automation.id && existing.status.is_live()
            }) {
                return Err("This automation is already running.".to_string());
            }
            workspace.automation_runs.push(run.clone());
            let mut kept = 0usize;
            let mut drop_ids: Vec<String> = Vec::new();
            for existing in workspace
                .automation_runs
                .iter()
                .rev()
                .filter(|existing| existing.automation_id == automation.id)
            {
                let holds_work = existing.status.is_live()
                    || existing.status == automations::AutomationRunStatus::AwaitingApproval;
                if holds_work {
                    continue;
                }
                kept += 1;
                if kept > AUTOMATION_RUN_HISTORY {
                    drop_ids.push(existing.id.clone());
                }
            }
            workspace
                .automation_runs
                .retain(|existing| !drop_ids.contains(&existing.id));
            let stored = workspace
                .automations
                .iter_mut()
                .find(|stored| stored.id == automation.id);
            if let Some(stored) = stored {
                stored.last_run_at = Some(now);
                Ok(stored.clone())
            } else {
                Err("That automation is no longer recorded.".to_string())
            }
        })?;
    emit_automation(app, &stored_automation);
    emit_automation_run(app, &run);

    let engine_app = app.clone();
    let engine_automation = automation.clone();
    let engine_project = project.clone();
    let engine_run = run.clone();
    // A dedicated thread rather than the blocking pool: a run legitimately
    // lasts many minutes, and it must not starve every other blocking command.
    std::thread::spawn(move || {
        execute_automation_run(&engine_app, engine_automation, engine_project, engine_run);
    });
    Ok(run)
}

/// The whole run on one thread. Never returns an error — every failure is
/// recorded on the run itself, because a run with no terminal state is the one
/// outcome the feature is not allowed to produce.
fn execute_automation_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    automation: automations::AutomationRecord,
    project: ProjectRecord,
    mut run: automations::AutomationRunRecord,
) {
    let outcome = drive_automation_run(app, &automation, &project, &mut run);
    let now = store::now_millis();
    if let Err(reason) = outcome {
        // A hard failure anywhere mid-run: record it honestly.
        if !matches!(
            run.status,
            automations::AutomationRunStatus::Cancelled | automations::AutomationRunStatus::Failed
        ) {
            run.status = automations::AutomationRunStatus::Failed;
        }
        if run.failure_reason.is_none() {
            run.failure_reason = Some(reason.clone());
        }
        run.push_event(now, "finished", &reason, None);
        // Leave no agent behind whatever went wrong.
        if let Some(session_id) = run.session_id.clone() {
            let _ = session_manager(app).stop_session(&session_id, &session_events(app));
        }
    }
    if run.finished_at.is_none() {
        run.finished_at = Some(store::now_millis());
    }
    let _ = save_automation_run(app, &run);
    AUTOMATION_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&run.id);
}

/// Resolves a saved routine's leading skill command at execution time. The
/// source is intentionally re-read rather than cached in the automation: a
/// skill is user-owned content, and the pinned id/digest are the guard against
/// silently changing which content a later run receives.
fn automation_prompt(
    automation: &automations::AutomationRecord,
    project: &ProjectRecord,
) -> Result<String, String> {
    if automation.skill_id.is_some() != automation.skill_digest.is_some() {
        return Err(
            "This routine has an incomplete skill pin. Edit it before running.".to_string(),
        );
    }
    // A routine written before skill pinning is ordinary legacy prompt text.
    // Do not reinterpret a leading slash just because a matching catalog skill
    // was added later; unattended runs only opt into skills when they store the
    // exact id and digest.
    if automation.skill_id.is_none() {
        return Ok(automation.prompt.clone());
    }

    let detections = runtime::detect_all();
    let resolution = skills::resolve_skill_invocation(
        &automation.runtime_id,
        Some(&project.canonical_path),
        &automation.prompt,
        &detections,
        false,
    );
    match resolution {
        skills::SkillResolution::NotSkill { provider_text, .. } => {
            if automation.skill_id.is_some() {
                Err("The routine's pinned skill command is no longer present. Edit it before running.".to_string())
            } else {
                Ok(provider_text)
            }
        }
        skills::SkillResolution::Resolved { invocation } => {
            if let (Some(skill_id), Some(skill_digest)) =
                (&automation.skill_id, &automation.skill_digest)
            {
                if invocation.skill_id != *skill_id || invocation.content_digest != *skill_digest {
                    return Err(
                        "The pinned skill changed. Edit the routine to choose the new skill source."
                            .to_string(),
                    );
                }
            }
            Ok(invocation.provider_text)
        }
        skills::SkillResolution::Ambiguous { message, .. }
        | skills::SkillResolution::Invalid { message, .. } => Err(message),
    }
}

fn drive_automation_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    automation: &automations::AutomationRecord,
    project: &ProjectRecord,
    run: &mut automations::AutomationRunRecord,
) -> Result<(), String> {
    let repo = stack::repository(Path::new(&project.canonical_path))?;
    let (config, _) = stack::load_config(&repo);
    let deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(automation.max_runtime_ms);

    // The precheck: "is there anything to do". Exit 0 means yes.
    if let Some(precheck) = automation.precheck.as_deref() {
        run.push_event(
            store::now_millis(),
            "precheck",
            &format!("Running precheck `{precheck}`."),
            None,
        );
        save_automation_run(app, run)?;
        let (status, summary, evidence) = verify::run_check(
            Path::new(&project.canonical_path),
            precheck,
            automation.precheck_timeout_ms,
        );
        let evidence = (!evidence.trim().is_empty()).then_some(evidence);
        match status {
            verify::VerificationStatus::Passed => {
                run.push_event(store::now_millis(), "precheck", &summary, evidence);
            }
            verify::VerificationStatus::Failed => {
                run.status = automations::AutomationRunStatus::Skipped;
                run.finished_at = Some(store::now_millis());
                run.push_event(
                    store::now_millis(),
                    "finished",
                    &format!("{summary} The precheck says there is nothing to do."),
                    evidence,
                );
                return save_automation_run(app, run);
            }
            _ => return Err(summary),
        }
    }

    // The isolated worktree. The user's own checkout is never touched.
    stack::create_worktree(&repo, &run.id, &run.base_commit)?;
    run.push_event(
        store::now_millis(),
        "worktree",
        &format!("Worktree created on `{}`.", run.branch),
        Some(run.worktree_path.clone()),
    );
    save_automation_run(app, run)?;
    let prepared = stack::prepare_worktree(&repo, Path::new(&run.worktree_path), &config);
    if prepared.setup_failed {
        return Err(prepared
            .setup_summary
            .unwrap_or_else(|| "The worktree's setup command failed.".to_string()));
    }
    if let Some(summary) = prepared.setup_summary {
        run.push_event(
            store::now_millis(),
            "worktree",
            &summary,
            prepared.setup_evidence,
        );
    }

    let gate_commands: Vec<String> = config
        .gate
        .iter()
        .map(|(_, command)| command.clone())
        .collect();
    let answers_root = app_data_file(app, "automations")?;
    let run_answers = answers_root.join(&run.id);
    fs::create_dir_all(&run_answers)
        .map_err(|error| format!("Could not prepare a place for the agent's answer: {error}"))?;

    let base_prompt = automation_prompt(automation, project)?;
    let mut prompt = base_prompt.clone();
    loop {
        run.status = automations::AutomationRunStatus::Running;
        run.push_event(
            store::now_millis(),
            "agent",
            &format!(
                "Attempt {} of {}: agent working.",
                run.attempt, run.max_attempts
            ),
            None,
        );
        save_automation_run(app, run)?;

        let answer_file = run_answers.join(format!("attempt-{}.txt", run.attempt));
        let launch = models::automation_launch_flags(
            &automation.runtime_id,
            &automation.permissions,
            &gate_commands,
            Some(&answer_file),
            &answers_root,
            run.attempt > 1 && automation.session_mode == automations::AutomationSessionMode::Reuse,
            &prompt,
        )?;
        let plan = session::plan_launch(
            &project.id,
            Some(&run.worktree_path),
            &automation.runtime_id,
            &runtime::detect_one,
            &|path| validate_project_path(path),
            &launch.args,
            None,
        )?;
        let request = session::SessionRequest {
            task_id: Some(run.id.clone()),
            agent_role: records::AgentRole::Builder,
            transport: session::SessionTransport::Pipes,
            columns: 120,
            rows: 40,
            capture_output: true,
            accepts_input: false,
            ..Default::default()
        };
        let session = {
            let _lifecycle = SWARM_LIFECYCLE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            session_manager(app).start_session(&plan, request, session_events(app))
        }?;
        run.session_id = Some(session.id.clone());
        save_automation_run(app, run)?;

        // Wait for the process itself — never for quiet output. Exit is the
        // only completion signal a headless run has, and it is a real one.
        let exited = loop {
            if automation_cancelled(&run.id) {
                let _ = session_manager(app).stop_session(&session.id, &session_events(app));
                run.status = automations::AutomationRunStatus::Cancelled;
                run.finished_at = Some(store::now_millis());
                run.push_event(
                    store::now_millis(),
                    "finished",
                    "The run was cancelled.",
                    None,
                );
                return save_automation_run(app, run);
            }
            if std::time::Instant::now() >= deadline {
                let _ = session_manager(app).stop_session(&session.id, &session_events(app));
                return Err(format!(
                    "The run hit its {}-minute limit and was stopped.",
                    automation.max_runtime_ms / 60_000
                ));
            }
            match session_manager(app).get_session(&session.id) {
                Some(record) if record.status.is_live() => {
                    std::thread::sleep(std::time::Duration::from_millis(AUTOMATION_POLL_MS));
                }
                Some(record) => break record,
                None => return Err("The agent's session disappeared.".to_string()),
            }
        };

        // What the agent said, from the CLI's own answer channel.
        let captured = session_manager(app)
            .captured_output(&session.id)
            .map(|(text, _)| text)
            .unwrap_or_default();
        let answer = match launch.transport {
            models::ProposalTransport::CapturedStdout => {
                match automations::parse_result_envelope(&captured) {
                    Some((text, cost)) => {
                        if cost.is_some() {
                            run.cost_usd = cost;
                        }
                        text
                    }
                    None => captured.clone(),
                }
            }
            models::ProposalTransport::OutputFile => {
                fs::read_to_string(&answer_file).unwrap_or_else(|_| captured.clone())
            }
        };
        let (clean, _) = conversation::scrub_secrets(&verify::strip_ansi(&answer));
        let clean = clean.trim();
        let summary: String = if clean.chars().count() > AUTOMATION_SUMMARY_CHARS {
            let tail: String = clean
                .chars()
                .rev()
                .take(AUTOMATION_SUMMARY_CHARS)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            format!("…{tail}")
        } else {
            clean.to_string()
        };
        if !summary.is_empty() {
            run.agent_summary = Some(summary.clone());
        }
        if exited.exit_code.is_some_and(|code| code != 0) {
            run.push_event(
                store::now_millis(),
                "agent",
                &format!(
                    "The agent exited with code {}.",
                    exited.exit_code.unwrap_or(-1)
                ),
                (!summary.is_empty()).then_some(summary),
            );
            return Err("The agent's process failed rather than finishing its work.".to_string());
        }
        run.push_event(
            store::now_millis(),
            "agent",
            &format!(
                "Attempt {}: agent finished. Nothing is done until verification says so.",
                run.attempt
            ),
            (!summary.is_empty()).then_some(summary),
        );

        // Verification. The gate checkpoints, runs every check and streams.
        run.status = automations::AutomationRunStatus::Verifying;
        save_automation_run(app, run)?;
        if gate_commands.is_empty() {
            run.push_event(
                store::now_millis(),
                "verification",
                "No gate is configured in proofstack.toml, so nothing was verified.",
                None,
            );
        } else {
            let bridge = automations::stack_record(run);
            let log_root = app_data_file(app, "stack-gates")?;
            let emitter = app.clone();
            let streaming_base = run.clone();
            let gate = stack::run_gate(&bridge, &config, &log_root, &|progress| {
                let mut streaming = streaming_base.clone();
                streaming.gate = Some(progress.clone());
                let _ = emitter.emit(AUTOMATION_RUN_EVENT, streaming);
            })?;
            let passed = gate.passed;
            let failed_names: Vec<String> = gate
                .checks
                .iter()
                .filter(|check| check.status != "passed")
                .map(|check| check.name.clone())
                .collect();
            run.gate = Some(gate);
            run.push_event(
                store::now_millis(),
                "verification",
                &if passed {
                    "Every verification check passed.".to_string()
                } else {
                    format!("Verification failed: {}.", failed_names.join(", "))
                },
                None,
            );
            save_automation_run(app, run)?;
        }

        // What actually changed, and the change budget.
        let diff = stack::diff(&automations::stack_record(run))?;
        run.files_changed = Some(diff.files.len() as u32);
        if let Some(limit) = automation.max_changed_files {
            if diff.files.len() as u32 > limit {
                run.push_event(
                    store::now_millis(),
                    "limit",
                    &format!(
                        "The attempt changed {} files, above the limit of {limit}. Stopping rather than continuing.",
                        diff.files.len()
                    ),
                    None,
                );
                return Err(format!(
                    "The attempt changed {} files, above the configured limit of {limit}.",
                    diff.files.len()
                ));
            }
        }

        match run.gate.as_ref().map(|gate| gate.passed) {
            // Verified — or nothing configured to verify with.
            Some(true) | None => {
                let now = store::now_millis();
                if diff.files.is_empty() {
                    // A read-only run: the agent's report is the artifact and
                    // there is nothing to approve. The empty worktree goes.
                    if let Ok(snapshot) = stack::discard(&repo, &automations::stack_record(run)) {
                        run.snapshot_commit = snapshot;
                    }
                    run.status = automations::AutomationRunStatus::Passed;
                    run.push_event(
                        now,
                        "finished",
                        "No files changed; the worktree was removed.",
                        None,
                    );
                } else {
                    run.status = automations::AutomationRunStatus::AwaitingApproval;
                    if run.gate.is_none() {
                        run.push_event(
                            now,
                            "approval",
                            "These changes are unverified — no gate is configured. Review them yourself before approving.",
                            None,
                        );
                    }
                    run.push_event(
                        now,
                        "approval",
                        &format!(
                            "{} file{} changed. The diff and proof await your decision.",
                            diff.files.len(),
                            if diff.files.len() == 1 { "" } else { "s" }
                        ),
                        None,
                    );
                }
                run.finished_at = Some(store::now_millis());
                return save_automation_run(app, run);
            }
            Some(false) if run.attempt < run.max_attempts => {
                // The ProofLoop: the exact failures go back to the agent.
                let gate = run.gate.clone().expect("checked above");
                prompt = automations::feedback_prompt(&base_prompt, &gate, run.attempt);
                run.attempt += 1;
                run.session_id = None;
                run.push_event(
                    store::now_millis(),
                    "retry",
                    &format!(
                        "Sending the verification failures back to the agent for attempt {} of {}.",
                        run.attempt, run.max_attempts
                    ),
                    None,
                );
                save_automation_run(app, run)?;
            }
            Some(false) => {
                run.status = automations::AutomationRunStatus::Failed;
                run.failure_reason = Some(format!(
                    "Verification failed after {} attempt{}. The worktree is kept for inspection.",
                    run.attempt,
                    if run.attempt == 1 { "" } else { "s" }
                ));
                run.finished_at = Some(store::now_millis());
                let reason = run.failure_reason.clone().unwrap_or_default();
                run.push_event(store::now_millis(), "finished", &reason, None);
                return save_automation_run(app, run);
            }
        }
    }
}

/// One scheduler pass: heal missing next-run stamps, fire what is due, skip
/// what was missed by more than its grace window.
fn automation_scheduler_tick(app: &AppHandle) {
    let now = store::now_millis();
    let outcome = with_workspace_if_changed(app, |workspace| {
        let executing: Vec<String> = workspace
            .automation_runs
            .iter()
            .filter(|run| run.status.is_live())
            .map(|run| run.automation_id.clone())
            .collect();
        let mut fire: Vec<String> = Vec::new();
        let mut touched: Vec<automations::AutomationRecord> = Vec::new();
        let mut changed = false;
        for automation in workspace.automations.iter_mut() {
            if automation.enabled && automation.next_run_at.is_none() {
                if let Some(schedule) = &automation.schedule {
                    automation.next_run_at = automations::next_run_at(schedule, now);
                    touched.push(automation.clone());
                    changed = true;
                }
            }
            let decision = automations::due(automation, now);
            if decision == automations::DueDecision::Wait {
                continue;
            }
            let schedule = automation.schedule.clone();
            if decision == automations::DueDecision::Run && !executing.contains(&automation.id) {
                fire.push(automation.id.clone());
            }
            // Aim at the next occurrence either way: a skipped run must not
            // fire late, and a firing one must not fire twice.
            automation.next_run_at = schedule
                .as_ref()
                .and_then(|schedule| automations::next_run_at(schedule, now));
            touched.push(automation.clone());
            changed = true;
        }
        Ok(((fire, touched), changed))
    });
    let Ok((fire, touched)) = outcome else { return };
    for automation in touched {
        emit_automation(app, &automation);
    }
    for automation_id in fire {
        // A refusal here — a race with a manual run, a vanished project — is
        // the run's own story, not the scheduler's.
        let _ = start_automation_run(app, &automation_id, "schedule");
    }
}

/// Marks runs the previous process abandoned and stamps missing schedules.
/// Called once at startup, before the scheduler thread exists.
fn recover_automations(app: &AppHandle) {
    let now = store::now_millis();
    let _ = with_workspace_if_changed(app, |workspace| {
        let mut changed = false;
        for run in workspace.automation_runs.iter_mut() {
            if run.status.is_live() {
                run.status = automations::AutomationRunStatus::Failed;
                run.failure_reason =
                    Some("FlagForge AI stopped while this run was executing.".to_string());
                run.finished_at = Some(now);
                run.push_event(
                    now,
                    "finished",
                    "FlagForge AI stopped while this run was executing, so it ends here rather than pretending to continue.",
                    None,
                );
                changed = true;
            }
        }
        for automation in workspace.automations.iter_mut() {
            if automation.enabled && automation.next_run_at.is_none() {
                if let Some(schedule) = &automation.schedule {
                    automation.next_run_at = automations::next_run_at(schedule, now);
                    changed = true;
                }
            }
        }
        Ok(((), changed))
    });
}

/// Everything the Automations surface reads in one call. Runs come newest
/// first; per-automation statistics are derived in the renderer from these.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AutomationsState {
    automations: Vec<automations::AutomationRecord>,
    runs: Vec<automations::AutomationRunRecord>,
    /// Rolled up from real run history, keyed by automation id.
    stats: std::collections::BTreeMap<String, automations::AutomationStats>,
}

#[tauri::command]
fn automations_state(app: AppHandle) -> Result<AutomationsState, String> {
    let workspace = load_workspace(&app)?;
    let stats = workspace
        .automations
        .iter()
        .map(|automation| {
            (
                automation.id.clone(),
                automations::stats(&automation.id, &workspace.automation_runs),
            )
        })
        .collect();
    let mut runs = workspace.automation_runs;
    runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));
    Ok(AutomationsState {
        automations: workspace.automations,
        runs,
        stats,
    })
}

#[tauri::command]
fn create_automation(
    app: AppHandle,
    draft: automations::AutomationDraft,
) -> Result<automations::AutomationRecord, String> {
    let now = store::now_millis();
    let mut record = automations::validate_draft(&draft, store::unique_id("auto"), now)?;
    if let Some(schedule) = &record.schedule {
        record.next_run_at = automations::next_run_at(schedule, now);
    }
    let stored = with_workspace(&app, |workspace| {
        if !workspace
            .projects
            .iter()
            .any(|project| project.id == record.project_id)
        {
            return Err("That project is not in this workspace.".to_string());
        }
        workspace.automations.push(record.clone());
        Ok(record.clone())
    })?;
    emit_automation(&app, &stored);
    Ok(stored)
}

#[tauri::command]
fn update_automation(
    app: AppHandle,
    id: String,
    draft: automations::AutomationDraft,
) -> Result<automations::AutomationRecord, String> {
    let now = store::now_millis();
    let validated = automations::validate_draft(&draft, id.clone(), now)?;
    let stored = with_workspace(&app, |workspace| {
        if !workspace
            .projects
            .iter()
            .any(|project| project.id == validated.project_id)
        {
            return Err("That project is not in this workspace.".to_string());
        }
        let stored = workspace
            .automations
            .iter_mut()
            .find(|automation| automation.id == id)
            .ok_or_else(|| "That automation is no longer recorded.".to_string())?;
        let mut next = validated.clone();
        next.created_at = stored.created_at;
        next.enabled = stored.enabled;
        next.last_run_at = stored.last_run_at;
        next.next_run_at = next
            .schedule
            .as_ref()
            .filter(|_| next.enabled)
            .and_then(|schedule| automations::next_run_at(schedule, now));
        *stored = next.clone();
        Ok(next)
    })?;
    emit_automation(&app, &stored);
    Ok(stored)
}

#[tauri::command]
fn set_automation_enabled(
    app: AppHandle,
    id: String,
    enabled: bool,
) -> Result<automations::AutomationRecord, String> {
    let now = store::now_millis();
    let stored = with_workspace(&app, |workspace| {
        let stored = workspace
            .automations
            .iter_mut()
            .find(|automation| automation.id == id)
            .ok_or_else(|| "That automation is no longer recorded.".to_string())?;
        stored.enabled = enabled;
        stored.updated_at = now;
        stored.next_run_at = if enabled {
            stored
                .schedule
                .as_ref()
                .and_then(|schedule| automations::next_run_at(schedule, now))
        } else {
            None
        };
        Ok(stored.clone())
    })?;
    emit_automation(&app, &stored);
    Ok(stored)
}

#[tauri::command]
fn delete_automation(app: AppHandle, id: String) -> Result<(), String> {
    with_workspace(&app, |workspace| {
        let holds_work = workspace.automation_runs.iter().any(|run| {
            run.automation_id == id
                && (run.status.is_live()
                    || run.status == automations::AutomationRunStatus::AwaitingApproval)
        });
        if holds_work {
            return Err(
                "This automation has a run executing or awaiting approval. Cancel or resolve it first."
                    .to_string(),
            );
        }
        let before = workspace.automations.len();
        workspace
            .automations
            .retain(|automation| automation.id != id);
        if workspace.automations.len() == before {
            return Err("That automation is no longer recorded.".to_string());
        }
        workspace
            .automation_runs
            .retain(|run| run.automation_id != id);
        Ok(())
    })?;
    let _ = app.emit(AUTOMATION_REMOVED_EVENT, id);
    Ok(())
}

#[tauri::command]
async fn run_automation_now(
    app: AppHandle,
    id: String,
) -> Result<automations::AutomationRunRecord, String> {
    tauri::async_runtime::spawn_blocking(move || start_automation_run(&app, &id, "manual"))
        .await
        .map_err(|error| format!("The run could not be started: {error}"))?
}

#[tauri::command]
fn cancel_automation_run(app: AppHandle, run_id: String) -> Result<(), String> {
    let run = automation_run(&app, &run_id)?;
    if !run.status.is_live() {
        return Err("That run has already finished.".to_string());
    }
    AUTOMATION_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(run_id);
    // The engine notices the flag between polls; stopping the session now just
    // shortens the wait.
    if let Some(session_id) = run.session_id {
        let _ = session_manager(&app).stop_session(&session_id, &session_events(&app));
    }
    Ok(())
}

#[tauri::command]
async fn automation_run_diff(app: AppHandle, run_id: String) -> Result<stack::StackDiff, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let run = automation_run(&app, &run_id)?;
        stack::diff(&automations::stack_record(&run))
    })
    .await
    .map_err(|error| format!("The diff could not be read: {error}"))?
}

#[tauri::command]
async fn automation_run_proof(
    app: AppHandle,
    run_id: String,
) -> Result<automations::AutomationProof, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let run = automation_run(&app, &run_id)?;
        let automation = automation_record(&app, &run.automation_id).unwrap_or_else(|_| {
            // The automation may have been deleted after the run; the proof
            // still stands on the run's own record.
            automations::AutomationRecord {
                id: run.automation_id.clone(),
                project_id: run.project_id.clone(),
                name: "(deleted automation)".to_string(),
                prompt: String::new(),
                runtime_id: String::new(),
                skill_id: None,
                skill_digest: None,
                precheck: None,
                precheck_timeout_ms: automations::DEFAULT_PRECHECK_TIMEOUT_MS,
                schedule: None,
                grace_ms: automations::DEFAULT_GRACE_MS,
                session_mode: automations::AutomationSessionMode::Fresh,
                max_retries: automations::DEFAULT_RETRIES,
                max_runtime_ms: automations::DEFAULT_MAX_RUNTIME_MS,
                max_changed_files: None,
                permissions: automations::AutomationPermissions::default(),
                enabled: false,
                created_at: run.started_at,
                updated_at: run.started_at,
                last_run_at: None,
                next_run_at: None,
            }
        });
        let diff = Path::new(&run.worktree_path)
            .is_dir()
            .then(|| stack::diff(&automations::stack_record(&run)).ok())
            .flatten();
        Ok(automations::proof(&automation, &run, diff.as_ref()))
    })
    .await
    .map_err(|error| format!("The proof could not be assembled: {error}"))?
}

#[tauri::command]
async fn approve_automation_run(
    app: AppHandle,
    run_id: String,
) -> Result<automations::AutomationRunRecord, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut run = automation_run(&app, &run_id)?;
        if run.status != automations::AutomationRunStatus::AwaitingApproval {
            return Err("Only a run awaiting approval can be approved.".to_string());
        }
        let project = stack_project(&app, &run.project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        let (config, _) = stack::load_config(&repo);
        let branch = stack::default_branch(&repo, &config)?
            .ok_or_else(|| "The default branch could not be determined.".to_string())?;
        let merged = stack::accept(
            &repo,
            &automations::stack_record(&run),
            &branch,
            !config.gate.is_empty(),
            false,
        )?;
        run.status = automations::AutomationRunStatus::Approved;
        run.merge_commit = Some(merged.clone());
        run.push_event(
            store::now_millis(),
            "approval",
            &format!(
                "Approved and merged into `{branch}` at {}.",
                &merged[..merged.len().min(10)]
            ),
            None,
        );
        save_automation_run(&app, &run)?;
        Ok(run)
    })
    .await
    .map_err(|error| format!("The run could not be approved: {error}"))?
}

#[tauri::command]
async fn discard_automation_run(
    app: AppHandle,
    run_id: String,
) -> Result<automations::AutomationRunRecord, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut run = automation_run(&app, &run_id)?;
        if run.status.is_live() {
            return Err("Cancel the run before discarding it.".to_string());
        }
        let project = stack_project(&app, &run.project_id)?;
        let repo = stack::repository(Path::new(&project.canonical_path))?;
        let snapshot = stack::discard(&repo, &automations::stack_record(&run))?;
        if snapshot.is_some() {
            run.snapshot_commit = snapshot;
        }
        if run.status == automations::AutomationRunStatus::AwaitingApproval {
            run.status = automations::AutomationRunStatus::Discarded;
        }
        run.push_event(
            store::now_millis(),
            "finished",
            "The worktree and branch were removed. A snapshot commit preserves what they held.",
            None,
        );
        save_automation_run(&app, &run)?;
        Ok(run)
    })
    .await
    .map_err(|error| format!("The run could not be discarded: {error}"))?
}

/* --- proofcheck: launch-readiness testing against a real page ---
 *
 * A run owns a hidden child webview end to end on one background thread:
 * navigate, instrument, measure, interact, then a pure reviewer pass that
 * scores what was captured. The renderer only reads state and presses
 * buttons. Credentials supplied for a run live on that thread's stack and
 * are never persisted.
 */

const PROOFCHECK_RUN_EVENT: &str = "proofcheck-run-update";
const PROOFCHECK_REMOVED_EVENT: &str = "proofcheck-run-removed";

/// Run ids asked to cancel. The engine polls this between pages; the entry
/// is removed when the run reaches a terminal state, whoever won the race.
static PROOFCHECK_CANCELS: Mutex<std::collections::BTreeSet<String>> =
    Mutex::new(std::collections::BTreeSet::new());

fn proofcheck_cancelled(run_id: &str) -> bool {
    PROOFCHECK_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(run_id)
}

fn emit_proofcheck_run(app: &AppHandle, run: &proofcheck::ProofCheckRunRecord) {
    let _ = app.emit(PROOFCHECK_RUN_EVENT, run.clone());
}

/// Persists the run's current state and tells every window about it.
fn save_proofcheck_run(
    app: &AppHandle,
    run: &proofcheck::ProofCheckRunRecord,
) -> Result<(), String> {
    with_workspace(app, |workspace| {
        match workspace
            .proofcheck_runs
            .iter_mut()
            .find(|stored| stored.id == run.id)
        {
            Some(stored) => *stored = run.clone(),
            None => workspace.proofcheck_runs.push(run.clone()),
        }
        Ok(())
    })?;
    emit_proofcheck_run(app, run);
    Ok(())
}

/// ProofCheck survives a restart honestly: any run the previous process
/// abandoned is closed as failed before anything could start a new one.
fn recover_proofchecks(app: &AppHandle) {
    let _ = with_workspace(app, |workspace| {
        proofcheck::abandon_live_runs(&mut workspace.proofcheck_runs, store::now_millis());
        Ok(())
    });
}

/// Validates a spec, persists the `Preparing` run, and hands it to a
/// dedicated thread — a run legitimately lasts minutes and must not starve
/// the blocking pool. Returns the record immediately; everything after
/// arrives as events.
fn launch_proofcheck(
    app: &AppHandle,
    spec: proofcheck::ProofCheckSpec,
) -> Result<proofcheck::ProofCheckRunRecord, String> {
    let credentials = spec
        .password
        .as_deref()
        .filter(|password| !password.trim().is_empty())
        .map(|password| proofcheck::engine::Credentials {
            username: spec.username.clone().unwrap_or_default(),
            password: password.to_string(),
        });
    let mut record =
        proofcheck::validate_spec(&spec, store::unique_id("prun"), 0, store::now_millis())?;

    // Numbering, the one-active-run check, and history pruning happen in one
    // transaction so two triggers racing cannot both get a run — and cannot
    // both own the single test webview.
    with_workspace(app, |workspace| {
        if workspace
            .proofcheck_runs
            .iter()
            .any(|run| run.status.is_live())
        {
            return Err(
                "A ProofCheck run is already executing. Cancel it before starting another."
                    .to_string(),
            );
        }
        record.number = workspace
            .proofcheck_runs
            .iter()
            .filter(|run| run.target_origin == record.target_origin)
            .map(|run| run.number)
            .max()
            .unwrap_or(0)
            + 1;
        workspace.proofcheck_runs.push(record.clone());
        let mut terminal_ids: Vec<String> = workspace
            .proofcheck_runs
            .iter()
            .filter(|run| run.target_origin == record.target_origin && !run.status.is_live())
            .map(|run| run.id.clone())
            .collect();
        if terminal_ids.len() > proofcheck::RUN_HISTORY {
            let overflow = terminal_ids.len() - proofcheck::RUN_HISTORY;
            let dropped: Vec<String> = terminal_ids.drain(0..overflow).collect();
            workspace
                .proofcheck_runs
                .retain(|run| !dropped.contains(&run.id));
        }
        Ok(())
    })?;
    emit_proofcheck_run(app, &record);

    let engine_app = app.clone();
    let mut engine_run = record.clone();
    std::thread::spawn(move || {
        let run_id = engine_run.id.clone();
        let save_app = engine_app.clone();
        let save = move |run: &proofcheck::ProofCheckRunRecord| {
            let _ = save_proofcheck_run(&save_app, run);
        };
        let cancel_id = run_id.clone();
        let cancelled = move || proofcheck_cancelled(&cancel_id);
        let host = proofcheck::engine::EngineHost {
            save: &save,
            cancelled: &cancelled,
        };
        proofcheck::engine::drive(&engine_app, &mut engine_run, credentials, &host);
        PROOFCHECK_CANCELS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&run_id);
    });
    Ok(record)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProofCheckState {
    runs: Vec<proofcheck::ProofCheckRunRecord>,
}

#[tauri::command]
fn proofcheck_state(app: AppHandle) -> Result<ProofCheckState, String> {
    let workspace = load_workspace(&app)?;
    let mut runs = workspace.proofcheck_runs;
    runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));
    Ok(ProofCheckState { runs })
}

#[tauri::command]
fn start_proofcheck(
    app: AppHandle,
    spec: proofcheck::ProofCheckSpec,
) -> Result<proofcheck::ProofCheckRunRecord, String> {
    launch_proofcheck(&app, spec)
}

/// Re-runs a finished run's stored configuration. Credentials are per-run
/// and were never stored, so a re-run is unauthenticated unless the caller
/// supplies them again through `start_proofcheck`.
#[tauri::command]
fn rerun_proofcheck(app: AppHandle, id: String) -> Result<proofcheck::ProofCheckRunRecord, String> {
    let workspace = load_workspace(&app)?;
    let previous = workspace
        .proofcheck_runs
        .iter()
        .find(|run| run.id == id)
        .ok_or_else(|| "That run is no longer recorded.".to_string())?;
    launch_proofcheck(
        &app,
        proofcheck::ProofCheckSpec {
            target_url: previous.target_url.clone(),
            project_id: previous.project_id.clone(),
            preset: previous.preset,
            max_pages: Some(previous.max_pages),
            max_duration_ms: Some(previous.max_duration_ms),
            priority_paths: previous.priority_paths.clone(),
            ignore_paths: previous.ignore_paths.clone(),
            allow_destructive: previous.allow_destructive,
            username: None,
            password: None,
        },
    )
}

#[tauri::command]
fn cancel_proofcheck_run(
    app: AppHandle,
    id: String,
) -> Result<proofcheck::ProofCheckRunRecord, String> {
    PROOFCHECK_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(id.clone());
    load_workspace(&app)?
        .proofcheck_runs
        .into_iter()
        .find(|run| run.id == id)
        .ok_or_else(|| "That run is no longer recorded.".to_string())
}

#[tauri::command]
fn delete_proofcheck_run(app: AppHandle, id: String) -> Result<(), String> {
    with_workspace(&app, |workspace| {
        let Some(run) = workspace.proofcheck_runs.iter().find(|run| run.id == id) else {
            return Err("That run is no longer recorded.".to_string());
        };
        if run.status.is_live() {
            return Err("That run is still executing. Cancel it first.".to_string());
        }
        workspace.proofcheck_runs.retain(|run| run.id != id);
        Ok(())
    })?;
    let _ = app.emit(PROOFCHECK_REMOVED_EVENT, id);
    Ok(())
}

/* --- ProofCheck 2.0: project-directory scanning ---
 *
 * A ProofCheck workspace remembers a project directory, the profile discovered
 * for it, and its scan history. A scan runs a plan of stages — deterministic
 * build/test and security scanners, plus read-only Claude agents — on one
 * background thread, driven by `proofcheck::orchestrator` through a host that
 * this section implements against the session manager and git. Scanning is
 * read-only: no source file is modified, and the report proves it by comparing
 * git status before and after.
 */

const PROOFCHECK_WORKSPACE_EVENT: &str = "proofcheck-workspace-update";
const PROOFCHECK_WORKSPACE_REMOVED_EVENT: &str = "proofcheck-workspace-removed";
const PROOFCHECK_SCAN_EVENT: &str = "proofcheck-scan-update";

/// Scan ids asked to cancel. The orchestrator polls this between stages.
static PROOFCHECK_SCAN_CANCELS: Mutex<std::collections::BTreeSet<String>> =
    Mutex::new(std::collections::BTreeSet::new());

fn proofcheck_scan_cancelled(scan_id: &str) -> bool {
    PROOFCHECK_SCAN_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .contains(scan_id)
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScanUpdate {
    workspace_id: String,
    scan: proofcheck::scan::ScanRecord,
}

/// Persists a scan into its workspace and tells every window about it.
fn save_proofcheck_scan(
    app: &AppHandle,
    workspace_id: &str,
    scan: &proofcheck::scan::ScanRecord,
) -> Result<(), String> {
    with_workspace(app, |workspace| {
        let Some(ws) = workspace
            .proofcheck_workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)
        else {
            return Err("That ProofCheck workspace is no longer recorded.".to_string());
        };
        ws.upsert_scan(scan.clone());
        Ok(())
    })?;
    let _ = app.emit(
        PROOFCHECK_SCAN_EVENT,
        ScanUpdate {
            workspace_id: workspace_id.to_string(),
            scan: scan.clone(),
        },
    );
    Ok(())
}

/// Closes out any scan the previous process abandoned, so none is stuck live.
fn recover_proofcheck_scans(app: &AppHandle) {
    let _ = with_workspace(app, |workspace| {
        for ws in workspace.proofcheck_workspaces.iter_mut() {
            proofcheck::scan::abandon_live_scans(&mut ws.scans, store::now_millis());
        }
        Ok(())
    });
}

/* --- the deterministic side effects a scan needs --- */

const PROOFCHECK_CMD_OUTPUT_CAP: usize = 24_000;

const PROOFCHECK_SKIPPED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".open-next",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    "Pods",
    ".build",
    "vendor",
    "coverage",
    ".agents",
    ".codex",
    ".claude",
    ".vscode",
    ".idea",
];

fn proofcheck_is_skipped_directory(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    PROOFCHECK_SKIPPED_DIRS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
        || lower.starts_with("build-")
        || matches!(
            lower.as_str(),
            "build"
                | "deriveddata"
                | "graphify-out"
                | "intermediates.noindex"
                | "modulecache.noindex"
                | "sourcepackages"
                | "xcuserdata"
        )
}

/// A bounded, read-only inventory of source files, for coverage and scoped
/// agent context. Skips vendored and build directories.
fn collect_source_files(dir: &std::path::Path, max: usize) -> Vec<String> {
    const SOURCE_EXT: &[&str] = &[
        "ts",
        "tsx",
        "js",
        "jsx",
        "mjs",
        "cjs",
        "vue",
        "svelte",
        "rs",
        "py",
        "go",
        "rb",
        "php",
        "java",
        "kt",
        "swift",
        "sql",
        "json",
        "yaml",
        "yml",
        "toml",
        "ini",
        "conf",
        "env",
        "html",
        "css",
        "hcl",
        "tf",
        "tfvars",
        "properties",
        "pem",
        "key",
    ];
    const SENSITIVE_NAMES: &[&str] = &[
        "Dockerfile",
        ".env",
        ".npmrc",
        ".pypirc",
        "id_rsa",
        "id_ed25519",
        ".htpasswd",
    ];
    let mut files = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut visited = 0usize;
    while let Some((path, depth)) = stack.pop() {
        if files.len() >= max || visited >= 12_000 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        let mut entries: Vec<_> = entries
            .take(12_000usize.saturating_sub(visited))
            .flatten()
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            visited += 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() && !kind.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                if depth < 12 && !proofcheck_is_skipped_directory(&name) {
                    stack.push((entry.path(), depth + 1));
                }
                continue;
            }
            let sensitive_name =
                SENSITIVE_NAMES.contains(&name.as_str()) || name.starts_with(".env.");
            if sensitive_name {
                if let Ok(rel) = entry.path().strip_prefix(dir) {
                    files.push(rel.to_string_lossy().into_owned());
                    if files.len() >= max {
                        break;
                    }
                }
                continue;
            }
            if let Some(ext) = std::path::Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
            {
                if SOURCE_EXT.contains(&ext) {
                    if let Ok(rel) = entry.path().strip_prefix(dir) {
                        files.push(rel.to_string_lossy().into_owned());
                        if files.len() >= max {
                            break;
                        }
                    }
                }
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

/// A bounded inventory of generated text artifacts. Build output is excluded
/// from normal source discovery so it cannot crowd out authored code, but it
/// must still be checked for secrets injected during a frontend build.
fn collect_artifact_files(dir: &std::path::Path, max: usize) -> Vec<String> {
    const GENERATED: &[&str] = &["dist", "build", "out", ".next", ".open-next"];
    const TEXT_EXT: &[&str] = &[
        "js", "mjs", "cjs", "jsx", "ts", "tsx", "html", "json", "map", "css",
    ];
    let mut files = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize, false)];
    let mut visited = 0usize;
    while let Some((path, depth, inside_generated)) = stack.pop() {
        if files.len() >= max || visited >= 16_000 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        let mut entries: Vec<_> = entries
            .take(12_000usize.saturating_sub(visited))
            .flatten()
            .collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            visited += 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !kind.is_file() && !kind.is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                let generated_root = GENERATED
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(&name))
                    || name.eq_ignore_ascii_case("build");
                let generated = inside_generated || generated_root;
                if depth < 12 && (generated_root || !proofcheck_is_skipped_directory(&name)) {
                    stack.push((entry.path(), depth + 1, generated));
                }
                continue;
            }
            if !inside_generated {
                continue;
            }
            let Some(ext) = std::path::Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
            else {
                continue;
            };
            if TEXT_EXT.contains(&ext) {
                if let Ok(rel) = entry.path().strip_prefix(dir) {
                    files.push(rel.to_string_lossy().into_owned());
                    if files.len() >= max {
                        break;
                    }
                }
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

/// The scoped file list handed to one agent stage — a keyword-filtered slice of
/// the source inventory, never the whole repository.
fn scan_context(dir: &std::path::Path, kind: proofcheck::plan::StageKind) -> String {
    use proofcheck::plan::StageKind;
    let files = collect_source_files(dir, 400);
    let keywords: &[&str] = match kind {
        StageKind::FrontendQa => &[
            "page",
            "route",
            "component",
            "view",
            ".tsx",
            ".jsx",
            ".vue",
            ".svelte",
            "app",
        ],
        StageKind::Backend => &[
            "server",
            "api",
            "route",
            "controller",
            "handler",
            "db",
            "model",
            "service",
        ],
        _ => &[],
    };
    let mut chosen: Vec<&String> = if keywords.is_empty() {
        files.iter().collect()
    } else {
        let matched: Vec<&String> = files
            .iter()
            .filter(|f| {
                let lower = f.to_lowercase();
                keywords.iter().any(|k| lower.contains(k))
            })
            .collect();
        if matched.is_empty() {
            files.iter().collect()
        } else {
            matched
        }
    };
    chosen.truncate(60);
    if chosen.is_empty() {
        "No source files were discovered.".to_string()
    } else {
        chosen
            .iter()
            .map(|f| f.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/* --- the autonomous investigation tool layer ---
 *
 * These are the real implementations behind the `ScanHost` tool methods the
 * investigation loop calls. Every one is scoped to the selected project
 * directory and, for runtime probes, to a locally launched instance of that
 * project — never an arbitrary host on the network. The `ToolScope` gate in
 * `tools.rs` is the first check; these functions re-verify on the way in.
 */

/// Scoped read of one project file. The path is resolved against the project
/// root and must stay inside it (the same lexical check `tools.rs` applies).
fn proofcheck_read_file(dir: &std::path::Path, path: &str) -> Option<String> {
    let scope = proofcheck::tools::ToolScope {
        project_root: dir.to_path_buf(),
        authorized_target: None,
    };
    if !scope.path_in_scope(path) {
        return None;
    }
    let resolved = if std::path::Path::new(path).is_absolute() {
        std::path::PathBuf::from(path)
    } else {
        dir.join(path)
    };
    let Ok(meta) = std::fs::metadata(&resolved) else {
        return None;
    };
    if !meta.is_file() || meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    use std::io::Read;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(&resolved).ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(4 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 4 * 1024 * 1024 || bytes.contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Scoped code search over the project's source files. Returns `file:line`
/// hits, bounded. Runs in-process over the same inventory the scan uses — no
/// shell, no external search tool.
fn proofcheck_search_code(dir: &std::path::Path, pattern: &str, max: usize) -> Vec<String> {
    let needle = pattern.to_ascii_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let files = collect_source_files(dir, 800);
    let mut hits = Vec::new();
    for file in files {
        let Some(text) = proofcheck_read_file(dir, &file) else {
            continue;
        };
        let lower = text.to_ascii_lowercase();
        for (line_index, line) in lower.lines().enumerate() {
            if line.contains(&needle) {
                hits.push(format!("{file}:{}", line_index + 1));
                if hits.len() >= max {
                    return hits;
                }
            }
        }
    }
    hits
}

/// A scoped, non-destructive probe of the authorized local target: a single
/// GET/HEAD to the dev server ProofCheck itself launched, never to anything
/// else. Returns a short response summary, or `None` when no target exists or
/// the request was refused.
fn run_scan_agent(
    app: &AppHandle,
    project_dir: &str,
    scan_id: &str,
    runtime_id: &str,
    prompt: &str,
    timeout_ms: u64,
) -> Result<String, proofcheck::orchestrator::AgentRunFailure> {
    use proofcheck::orchestrator::AgentRunFailure;
    if runtime_id.is_empty() {
        return Err(AgentRunFailure::Unavailable);
    }
    let permissions = automations::AutomationPermissions {
        modify_files: false,
        run_gate_commands: false,
    };
    let owned_root = app_data_file(app, "proofcheck").map_err(|_| AgentRunFailure::LaunchFailed)?;
    std::fs::create_dir_all(&owned_root).map_err(|_| AgentRunFailure::LaunchFailed)?;
    let answer_file = owned_root.join(format!("{scan_id}-agent.txt"));
    let _ = std::fs::remove_file(&answer_file);
    let launch = models::automation_launch_flags(
        runtime_id,
        &permissions,
        &[],
        Some(&answer_file),
        &owned_root,
        false,
        prompt,
    )
    .map_err(|_| AgentRunFailure::LaunchFailed)?;
    let plan = session::plan_launch(
        "proofcheck-scan",
        Some(project_dir),
        runtime_id,
        &runtime::detect_one,
        &|path| validate_project_path(path),
        &launch.args,
        None,
    )
    .map_err(|_| AgentRunFailure::LaunchFailed)?;
    let request = session::SessionRequest {
        task_id: Some(scan_id.to_string()),
        agent_role: records::AgentRole::Builder,
        transport: session::SessionTransport::Pipes,
        columns: 120,
        rows: 40,
        capture_output: true,
        accepts_input: false,
        ..Default::default()
    };
    let session = {
        let _lifecycle = SWARM_LIFECYCLE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        session_manager(app).start_session(&plan, request, session_events(app))
    }
    .map_err(|_| AgentRunFailure::LaunchFailed)?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let exited = loop {
        if proofcheck_scan_cancelled(scan_id) {
            let _ = session_manager(app).stop_session(&session.id, &session_events(app));
            let _ = std::fs::remove_file(&answer_file);
            return Err(AgentRunFailure::Cancelled);
        }
        if std::time::Instant::now() >= deadline {
            let _ = session_manager(app).stop_session(&session.id, &session_events(app));
            let _ = std::fs::remove_file(&answer_file);
            return Err(AgentRunFailure::TimedOut);
        }
        match session_manager(app).get_session(&session.id) {
            Some(record) if record.status.is_live() => {
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
            Some(record) => break record,
            None => {
                let _ = std::fs::remove_file(&answer_file);
                return Err(AgentRunFailure::SessionLost);
            }
        }
    };
    if exited.status != session::RuntimeSessionStatus::Completed || exited.exit_code != Some(0) {
        let _ = std::fs::remove_file(&answer_file);
        return Err(AgentRunFailure::ProcessFailed);
    }
    let (captured, truncated) = session_manager(app)
        .captured_output(&session.id)
        .map(|(text, truncated)| (text, truncated))
        .unwrap_or_default();
    // The answer rides on the transport the launch resolved: Claude Code's JSON
    // envelope on stdout, or the CLI's own answer file where one was named.
    // Both fall back to the raw capture so the finding parser can still pull a
    // JSON object out of prose.
    let from_file = std::fs::read_to_string(&answer_file).unwrap_or_default();
    if truncated && from_file.trim().is_empty() {
        let _ = std::fs::remove_file(&answer_file);
        return Err(AgentRunFailure::TruncatedOutput);
    }
    let answer = if !from_file.trim().is_empty() {
        from_file
    } else {
        automations::parse_result_envelope(&captured)
            .map(|(text, _)| text)
            .unwrap_or(captured)
    };
    let _ = std::fs::remove_file(&answer_file);
    if answer.trim().is_empty() {
        Err(AgentRunFailure::EmptyOutput)
    } else {
        Ok(answer)
    }
}

/// The live host: binds the orchestrator's side effects to one scan.
struct LiveScanHost<'a> {
    app: &'a AppHandle,
    project_dir: std::path::PathBuf,
    workspace_id: String,
    scan_id: String,
    /// The agent CLI this scan's agent stages run under — Claude Code by
    /// default, or the next authorized CLI on this machine.
    runtime_id: String,
    allow_project_commands: bool,
    authorized_target: Option<proofcheck::tools::AuthorizedTarget>,
}

impl proofcheck::orchestrator::ScanHost for LiveScanHost<'_> {
    fn now(&self) -> u64 {
        store::now_millis()
    }
    fn cancelled(&self) -> bool {
        proofcheck_scan_cancelled(&self.scan_id)
    }
    fn emit(&self, scan: &proofcheck::scan::ScanRecord) {
        let _ = save_proofcheck_scan(self.app, &self.workspace_id, scan);
    }
    fn git_status(&self) -> Option<String> {
        runtime::git_status_porcelain(&self.project_dir)
    }
    fn run_command(
        &self,
        program: &str,
        args: &[String],
        timeout_ms: u64,
    ) -> proofcheck::orchestrator::CommandOutcome {
        if !self.allow_project_commands {
            return proofcheck::orchestrator::CommandOutcome {
                ran: false,
                code: None,
                signal: None,
                timed_out: false,
                cancelled: false,
                missing_executable: false,
                blocked: true,
                duration_ms: 0,
                stdout: String::new(),
                stderr: "Project commands were not enabled for this scan.".into(),
            };
        }
        let output = runtime::run_project_command_cancellable(
            &self.project_dir,
            program,
            args,
            timeout_ms,
            PROOFCHECK_CMD_OUTPUT_CAP,
            &|| self.cancelled(),
        );
        proofcheck::orchestrator::CommandOutcome {
            ran: output.ran,
            code: output.code,
            signal: output.signal,
            timed_out: output.timed_out,
            cancelled: output.cancelled,
            missing_executable: output.missing_executable,
            blocked: false,
            duration_ms: output.duration_ms,
            stdout: output.stdout,
            stderr: output.stderr,
        }
    }
    fn scanner_available(&self, name: &str) -> bool {
        proofcheck::scanners::adapters()
            .iter()
            .find(|adapter| adapter.name() == name)
            .map(|adapter| adapter.available())
            .unwrap_or(false)
    }
    fn run_scanner(
        &self,
        program: &str,
        args: &[String],
        timeout_ms: u64,
    ) -> proofcheck::orchestrator::CommandOutcome {
        let outcome = runtime::run_project_command_cancellable(
            &self.project_dir,
            program,
            args,
            timeout_ms,
            8 * 1024 * 1024,
            &|| self.cancelled(),
        );
        proofcheck::orchestrator::CommandOutcome {
            ran: outcome.ran,
            code: outcome.code,
            signal: outcome.signal,
            timed_out: outcome.timed_out,
            cancelled: outcome.cancelled,
            missing_executable: outcome.missing_executable,
            blocked: false,
            duration_ms: outcome.duration_ms,
            stdout: outcome.stdout,
            stderr: outcome.stderr,
        }
    }
    fn run_agent(
        &self,
        prompt: &str,
        timeout_ms: u64,
    ) -> Result<String, proofcheck::orchestrator::AgentRunFailure> {
        run_scan_agent(
            self.app,
            &self.project_dir.to_string_lossy(),
            &self.scan_id,
            &self.runtime_id,
            prompt,
            timeout_ms,
        )
    }
    fn context_for(&self, kind: proofcheck::plan::StageKind) -> String {
        scan_context(&self.project_dir, kind)
    }
    fn source_file_count(&self) -> u32 {
        // One extra entry is a sentinel: 5,000 is an exact count only if the
        // inventory actually ends there. The report flags 5,001 as a lower
        // bound instead of presenting the cap as the complete repository.
        collect_source_files(&self.project_dir, 5_001).len() as u32
    }

    fn project_dir(&self) -> &std::path::Path {
        &self.project_dir
    }
    fn authorized_target(&self) -> Option<proofcheck::tools::AuthorizedTarget> {
        self.authorized_target.clone()
    }
    fn source_files(&self, max: usize) -> Vec<String> {
        collect_source_files(&self.project_dir, max)
    }
    fn artifact_files(&self, max: usize) -> Vec<String> {
        collect_artifact_files(&self.project_dir, max)
    }
    fn read_file(&self, path: &str) -> Option<String> {
        proofcheck_read_file(&self.project_dir, path)
    }
    fn search_code(&self, pattern: &str) -> Vec<String> {
        proofcheck_search_code(&self.project_dir, pattern, 200)
    }
    fn send_authorized_local_request(&self, method: &str, path: &str) -> Option<String> {
        self.send_authorized_local_response(method, path)
            .map(|response| response.body)
    }
    fn send_authorized_local_response(
        &self,
        method: &str,
        path: &str,
    ) -> Option<proofcheck::tools::RuntimeResponse> {
        let target = self.authorized_target.as_ref()?;
        proofcheck::tools::request_authorized_local(target, method, path).ok()
    }
    fn kev_cves(&self) -> Result<std::collections::BTreeSet<String>, String> {
        proofcheck::scanners::fetch_kev().map(|snapshot| snapshot.cves)
    }
    fn stop_local_target(&self) {
        // No service is launched by the source/dependency scan.
    }
}

/* --- ProofCheck 2.0 commands --- */

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProofCheckWorkspacesState {
    workspaces: Vec<proofcheck::workspace::ProofCheckWorkspace>,
}

#[tauri::command]
fn proofcheck_workspaces_state(app: AppHandle) -> Result<ProofCheckWorkspacesState, String> {
    let workspace = load_workspace(&app)?;
    let mut workspaces = workspace.proofcheck_workspaces;
    workspaces.sort_by_key(|ws| std::cmp::Reverse(ws.last_scan_at.unwrap_or(ws.created_at)));
    Ok(ProofCheckWorkspacesState { workspaces })
}

#[tauri::command]
fn create_proofcheck_workspace(
    app: AppHandle,
    name: String,
    directory: String,
) -> Result<proofcheck::workspace::ProofCheckWorkspace, String> {
    let clean = proofcheck::workspace::clean_name(&name)?;
    let canonical = validate_project_path(&directory)?;
    let profile = proofcheck::discovery::discover(&canonical);
    let ws = proofcheck::workspace::ProofCheckWorkspace {
        id: store::unique_id("pcw"),
        name: clean,
        project_dir: canonical.to_string_lossy().into_owned(),
        profile,
        created_at: store::now_millis(),
        last_scan_at: None,
        folder_accessible: true,
        scans: Vec::new(),
    };
    with_workspace(&app, |workspace| {
        workspace.proofcheck_workspaces.insert(0, ws.clone());
        Ok(())
    })?;
    let _ = app.emit(PROOFCHECK_WORKSPACE_EVENT, ws.clone());
    Ok(ws)
}

/// Remote clients choose from a project already registered by Desktop rather
/// than sending a filesystem path. This keeps ProofCheck creation useful on a
/// phone while preserving the same path validation and discovery transaction
/// as the local command.
fn create_proofcheck_workspace_for_project(
    app: AppHandle,
    project_id: String,
    name: String,
) -> Result<proofcheck::workspace::ProofCheckWorkspace, String> {
    let directory = load_workspace(&app)?
        .projects
        .into_iter()
        .find(|project| project.id == project_id)
        .ok_or_else(|| "That project is no longer in FlagForge AI.".to_string())?
        .canonical_path;
    create_proofcheck_workspace(app, name, directory)
}

/// Re-validates the directory and re-discovers the profile — used when the
/// folder may have moved or its contents changed.
#[tauri::command]
fn refresh_proofcheck_workspace(
    app: AppHandle,
    id: String,
) -> Result<proofcheck::workspace::ProofCheckWorkspace, String> {
    let stored = load_workspace(&app)?
        .proofcheck_workspaces
        .into_iter()
        .find(|ws| ws.id == id)
        .ok_or_else(|| "That ProofCheck workspace is no longer recorded.".to_string())?;

    let (profile, accessible) = match validate_project_path(&stored.project_dir) {
        Ok(canonical) => (proofcheck::discovery::discover(&canonical), true),
        Err(_) => (stored.profile.clone(), false),
    };
    let updated = with_workspace(&app, |workspace| {
        let Some(ws) = workspace
            .proofcheck_workspaces
            .iter_mut()
            .find(|ws| ws.id == id)
        else {
            return Err("That ProofCheck workspace is no longer recorded.".to_string());
        };
        ws.profile = profile.clone();
        ws.folder_accessible = accessible;
        Ok(ws.clone())
    })?;
    let _ = app.emit(PROOFCHECK_WORKSPACE_EVENT, updated.clone());
    Ok(updated)
}

#[tauri::command]
fn delete_proofcheck_workspace(app: AppHandle, id: String) -> Result<(), String> {
    with_workspace(&app, |workspace| {
        let Some(ws) = workspace
            .proofcheck_workspaces
            .iter()
            .find(|ws| ws.id == id)
        else {
            return Err("That ProofCheck workspace is no longer recorded.".to_string());
        };
        if ws.scans.iter().any(|scan| scan.status.is_live()) {
            return Err("A scan is still running. Cancel it first.".to_string());
        }
        workspace.proofcheck_workspaces.retain(|ws| ws.id != id);
        Ok(())
    })?;
    let _ = app.emit(PROOFCHECK_WORKSPACE_REMOVED_EVENT, id);
    Ok(())
}

#[tauri::command]
fn start_proofcheck_scan(
    app: AppHandle,
    workspace_id: String,
    mode: proofcheck::scan::ScanMode,
    allow_project_commands: Option<bool>,
    runtime_target: Option<proofcheck::tools::AuthorizedTarget>,
) -> Result<proofcheck::scan::ScanRecord, String> {
    if let Some(target) = &runtime_target {
        if !target.is_local() {
            return Err(
                "Runtime testing requires an explicitly authorized local HTTP target (localhost/127.0.0.1)."
                    .to_string(),
            );
        }
    }
    // Build the scan record and enforce one-live-scan-per-workspace in a single
    // transaction so two triggers cannot both start against the same directory.
    let (record, plan, project_dir) = {
        let stored = load_workspace(&app)?
            .proofcheck_workspaces
            .into_iter()
            .find(|ws| ws.id == workspace_id)
            .ok_or_else(|| "That ProofCheck workspace is no longer recorded.".to_string())?;
        let canonical = validate_project_path(&stored.project_dir)?;
        let profile = proofcheck::discovery::discover(&canonical);
        let plan = proofcheck::plan::build_plan(&profile, mode);
        let runtime_metadata = collect_source_files(&canonical, 160)
            .into_iter()
            .filter(|path| {
                let lower = path.to_ascii_lowercase();
                lower.ends_with("package.json")
                    || lower.ends_with("cargo.toml")
                    || lower.ends_with("readme")
                    || lower.ends_with("readme.md")
                    || lower.ends_with("dockerfile")
                    || lower.contains("docker-compose")
            })
            .filter_map(|path| {
                proofcheck_read_file(&canonical, &path).map(|contents| (path, contents))
            })
            .collect::<Vec<_>>();
        let runtime_candidates = proofcheck::tools::discover_runtime_candidates(&runtime_metadata);
        let record = proofcheck::scan::ScanRecord {
            id: store::unique_id("scan"),
            workspace_id: workspace_id.clone(),
            number: 0,
            mode,
            status: proofcheck::scan::ScanStatus::Queued,
            completion_status: proofcheck::scan::ScanCompletionStatus::CompleteWithLimitations,
            profile,
            started_at: store::now_millis(),
            finished_at: None,
            stages: plan.initial_stages(),
            timeline: Vec::new(),
            findings: Vec::new(),
            command_checks: Vec::new(),
            coverage: Vec::new(),
            breakdown: None,
            summary: None,
            final_review: None,
            agent_runtime: None,
            runtime_target: runtime_target.clone(),
            runtime_candidates,
            checks_skipped: Vec::new(),
            tools_unavailable: Vec::new(),
            files_analyzed: 0,
            dependencies_checked: 0,
            routes_tested: 0,
            analysis_symbols: 0,
            analysis_edges: 0,
            repo_dirty_before: false,
            repo_modified: false,
            failure_reason: None,
            investigation: None,
        };
        (record, plan, canonical)
    };

    // Pick the agent CLI the scan's agent stages run under: Claude Code first,
    // then any other agent CLI authorized (installed, launchable) on this
    // machine whose documented stance keeps a scan read-only. Nothing is
    // invented here — the picker is pure over detection results.
    let agent_runtime =
        runtime::choose_automation_runtime(&runtime::detect_all(), runtime::RUNTIME_CLAUDE_CODE)
            .map(|pick| proofcheck::scan::ScanAgentRuntime {
                id: pick.runtime_id.to_string(),
                display_name: pick.display_name,
                fallback: pick.fell_back,
                signed_in_confirmed: pick.signed_in_confirmed,
            });

    let mut record = record;
    record.agent_runtime = agent_runtime.clone();
    if let Some(picked) = &agent_runtime {
        if picked.fallback {
            record.push_event(
                store::now_millis(),
                "started",
                &format!(
                    "Claude Code is unavailable; using {} for this scan instead",
                    picked.display_name
                ),
            );
        }
    }

    let record = with_workspace(&app, |workspace| {
        let Some(ws) = workspace
            .proofcheck_workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)
        else {
            return Err("That ProofCheck workspace is no longer recorded.".to_string());
        };
        if ws.scans.iter().any(|scan| scan.status.is_live()) {
            return Err("A scan is already running for this workspace.".to_string());
        }
        let mut record = record.clone();
        record.number = ws.next_scan_number();
        ws.upsert_scan(record.clone());
        Ok(record)
    })?;
    let _ = app.emit(
        PROOFCHECK_SCAN_EVENT,
        ScanUpdate {
            workspace_id: workspace_id.clone(),
            scan: record.clone(),
        },
    );

    let scan_app = app.clone();
    let mut scan_record = record.clone();
    let runtime_id = agent_runtime
        .as_ref()
        .map(|picked| picked.id.clone())
        .unwrap_or_default();
    std::thread::spawn(move || {
        let host = LiveScanHost {
            app: &scan_app,
            project_dir,
            workspace_id: workspace_id.clone(),
            scan_id: scan_record.id.clone(),
            runtime_id,
            allow_project_commands: allow_project_commands.unwrap_or(false),
            authorized_target: scan_record.runtime_target.clone(),
        };
        proofcheck::orchestrator::drive(&mut scan_record, &plan, &host);
        PROOFCHECK_SCAN_CANCELS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&scan_record.id);
    });
    Ok(record)
}

#[tauri::command]
fn cancel_proofcheck_scan(_app: AppHandle, scan_id: String) -> Result<(), String> {
    // Setting the flag is the whole mechanism: the orchestrator checks it
    // between stages, and `run_scan_agent` polls it while an agent session is
    // live and stops that session itself when it flips. Any command already
    // running finishes or hits its own timeout.
    PROOFCHECK_SCAN_CANCELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(scan_id);
    Ok(())
}

/// Records a user's triage decision on a finding and re-scores the scan from
/// it — a false-positive or accepted-risk finding stops counting, a fixed one
/// too, and the launch score and verdict update to match.
#[tauri::command]
fn set_proofcheck_triage(
    app: AppHandle,
    workspace_id: String,
    scan_id: String,
    finding_id: String,
    triage: proofcheck::scan::Triage,
) -> Result<proofcheck::scan::ScanRecord, String> {
    let updated = with_workspace(&app, |workspace| {
        let Some(ws) = workspace
            .proofcheck_workspaces
            .iter_mut()
            .find(|ws| ws.id == workspace_id)
        else {
            return Err("That ProofCheck workspace is no longer recorded.".to_string());
        };
        let Some(scan) = ws.scans.iter_mut().find(|scan| scan.id == scan_id) else {
            return Err("That scan is no longer recorded.".to_string());
        };
        let Some(finding) = scan.findings.iter_mut().find(|f| f.id == finding_id) else {
            return Err("That finding is no longer recorded.".to_string());
        };
        finding.triage = triage;
        // Re-score with the same categories that were evaluated in this scan.
        let evaluated = proofcheck::orchestrator::evaluated_from_stages(scan);
        scan.breakdown = Some(proofcheck::orchestrator::score_scan(scan, &evaluated));
        Ok(scan.clone())
    })?;
    let _ = app.emit(
        PROOFCHECK_SCAN_EVENT,
        ScanUpdate {
            workspace_id,
            scan: updated.clone(),
        },
    );
    Ok(updated)
}

/// Dev-only end-to-end probe: `PROOFCHECK_SELFTEST=<url>` runs the real
/// engine against the URL at startup, writes the finished run as JSON to
/// `PROOFCHECK_SELFTEST_OUT` (or stdout), and exits. Nothing is persisted —
/// the probe proves the engine, it does not write history.
fn proofcheck_selftest(app: &AppHandle) {
    let Ok(url) = std::env::var("PROOFCHECK_SELFTEST") else {
        return;
    };
    let handle = app.clone();
    std::thread::spawn(move || {
        // The main window is created around setup; wait for it to exist.
        for _ in 0..40 {
            if handle.get_window("main").is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        let preset = match std::env::var("PROOFCHECK_SELFTEST_PRESET").as_deref() {
            Ok("quick") => proofcheck::ProofCheckPreset::Quick,
            Ok("launchAudit") => proofcheck::ProofCheckPreset::LaunchAudit,
            _ => proofcheck::ProofCheckPreset::Standard,
        };
        let credentials = std::env::var("PROOFCHECK_SELFTEST_PASSWORD")
            .ok()
            .filter(|password| !password.is_empty())
            .map(|password| proofcheck::engine::Credentials {
                username: std::env::var("PROOFCHECK_SELFTEST_USER").unwrap_or_default(),
                password,
            });
        // Cancel after N milliseconds, so the stop path can be exercised
        // against a real run rather than only reasoned about.
        let cancel_after: Option<u64> = std::env::var("PROOFCHECK_SELFTEST_CANCEL_MS")
            .ok()
            .and_then(|value| value.parse().ok());
        let started = store::now_millis();
        let spec = proofcheck::ProofCheckSpec {
            target_url: url,
            project_id: None,
            preset,
            max_pages: None,
            max_duration_ms: std::env::var("PROOFCHECK_SELFTEST_MAX_MS")
                .ok()
                .and_then(|value| value.parse().ok()),
            priority_paths: Vec::new(),
            ignore_paths: Vec::new(),
            allow_destructive: true,
            username: None,
            password: credentials.as_ref().map(|creds| creds.password.clone()),
        };
        let outcome =
            proofcheck::validate_spec(&spec, "prun_selftest".to_string(), 1, store::now_millis())
                .map(|mut run| {
                    let save = |_: &proofcheck::ProofCheckRunRecord| {};
                    let cancelled = move || {
                        cancel_after.is_some_and(|after| {
                            store::now_millis().saturating_sub(started) > after
                        })
                    };
                    let host = proofcheck::engine::EngineHost {
                        save: &save,
                        cancelled: &cancelled,
                    };
                    proofcheck::engine::drive(&handle, &mut run, credentials, &host);
                    run
                });
        let report = match outcome {
            Ok(run) => serde_json::to_string_pretty(&run)
                .unwrap_or_else(|error| format!("{{\"error\":\"{error}\"}}")),
            Err(error) => format!("{{\"error\":{}}}", serde_json::Value::String(error)),
        };
        match std::env::var("PROOFCHECK_SELFTEST_OUT") {
            Ok(path) => {
                let _ = std::fs::write(path, &report);
            }
            Err(_) => println!("PROOFCHECK_SELFTEST_REPORT {report}"),
        }
        handle.exit(0);
    });
}

fn show_main_window<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

pub fn run_simulator_mcp() {
    simulator_manager::run_stdio();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(auth::protect_handler(tauri::generate_handler![
            list_projects,
            workspace_warnings,
            auth_session,
            auth_sign_in,
            auth_open_checkout,
            auth_open_sign_in,
            auth_open_sign_up,
            auth_open_reset,
            auth_refresh,
            auth_sign_out,
            open_project,
            forget_project,
            prepare_project_context,
            load_task_state,
            save_task_draft,
            create_task_plan,
            list_agent_runs,
            list_agent_events,
            model_catalog,
            detect_runtimes,
            list_installed_skills,
            list_skill_install_providers,
            install_skill_from_github,
            resolve_skill_invocation,
            skill_reconciliation_plan,
            apply_skill_reconciliation,
            configure_agent,
            auto_permissions,
            set_auto_permissions,
            reset_agent,
            provider_accounts,
            provider_oauth_config,
            start_provider_oauth,
            reopen_provider_oauth,
            provider_oauth_status,
            cancel_provider_oauth,
            refresh_provider_connection,
            agent_tool_statuses,
            agent_plugin_ids,
            available_agent_tools,
            execute_agent_tool,
            add_provider_account,
            login_provider_account,
            cancel_provider_account_login,
            activate_provider_account,
            use_system_default_account,
            remove_provider_account,
            stack_state,
            start_stack_task,
            stack_history,
            checkpoint_stack_task,
            rewind_stack_task,
            run_stack_gate,
            start_stack_race,
            finish_stack_race,
            run_stack_queue,
            stack_diff,
            accept_stack_task,
            discard_stack_task,
            restore_stack_task,
            cleanup_stack_orphans,
            start_runtime_session,
            start_agent_session,
            agent_models::list_agent_models,
            opencode::list_opencode_models,
            agent_chat::agent_chat_turn,
            sync_agent_profiles,
            list_agent_conversations,
            agent_conversation_history,
            delete_agent_conversation,
            delete_agent_conversations_for_agent,
            agent_chat::agent_chat_stop,
            agent_chat::summarize_runtime_activity,
            computer_use::computer_use_status,
            computer_use::computer_use_set_enabled,
            computer_use::computer_use_set_allow_remote,
            computer_use::computer_use_request_permissions,
            computer_use::computer_use_open_settings,
            computer_use::computer_use_stop_session,
            simulator_manager::simulator_workspace,
            simulator_manager::simulator_list,
            simulator_manager::simulator_ensure_device,
            simulator_manager::simulator_runtimes,
            simulator_manager::simulator_boot,
            simulator_manager::simulator_shutdown,
            simulator_manager::simulator_create,
            simulator_manager::simulator_clone,
            simulator_manager::simulator_delete,
            simulator_manager::simulator_install_app,
            simulator_manager::simulator_launch_app,
            simulator_manager::simulator_terminate_app,
            simulator_manager::simulator_slim_status,
            simulator_manager::simulator_slim_enable,
            simulator_manager::simulator_slim_disable,
            simulator_manager::simulator_slim_verify,
            simulator_manager::simulator_slim_doctor,
            simulator_manager::simulator_resources,
            simulator_manager::simulator_record_baseline,
            simulator_manager::simulator_logs,
            simulator_manager::simulator_take_screenshot,
            simulator_manager::simulator_snapshot,
            simulator_manager::simulator_display_start,
            simulator_manager::simulator_display_stop,
            simulator_manager::simulator_display_set_policy,
            simulator_manager::simulator_input,
            simulator_manager::simulator_permissions,
            simulator_manager::simulator_request_permissions,
            simulator_manager::simulator_open_privacy_settings,
            simulator_manager::simulator_pool_acquire,
            simulator_manager::simulator_pool_release,
            simulator_manager::simulator_load_config,
            simulator_manager::simulator_save_config,
            simulator_manager::simulator_clipboard,
            write_runtime_session_input,
            submit_runtime_session_prompt,
            submit_runtime_session_skill,
            resize_runtime_session,
            interrupt_runtime_session,
            stop_runtime_session,
            list_runtime_sessions,
            get_runtime_session,
            terminal_activity,
            set_terminal_activity_summary,
            terminal_activity_file,
            runtime_session_output,
            start_workspace_sessions,
            stop_workspace_sessions,
            stop_all_sessions,
            session_resources,
            provider_usage,
            token_activity,
            workspace_sessions,
            manager_capacity,
            build_manager_plan,
            update_manager_task,
            remove_manager_task,
            approve_manager_plan,
            cancel_manager_request,
            launch_manager_agent,
            dispatch_manager_prompt,
            manager_state,
            manager_brain_options,
            start_manager_brain,
            manager_brain_state,
            answer_manager_questions,
            retry_manager_brain,
            use_deterministic_plan,
            cancel_manager_brain,
            manager_conversation,
            send_manager_message,
            approve_manager_proposal,
            approve_swarm_proposal,
            swarm_workspace_state,
            acknowledge_swarm_dirty_checkout,
            prepare_swarm_workspaces,
            cleanup_swarm_worktree,
            archive_swarm_orphan,
            delete_swarm_orphan,
            launch_swarm,
            launch_squad,
            restart_squad_agent,
            search_project_paths,
            swarm_dashboard,
            swarm_message_history,
            swarm_message_content,
            advance_swarm,
            send_swarm_message,
            acknowledge_swarm_message,
            confirm_swarm_criterion,
            retry_swarm_task,
            cancel_swarm_task,
            resume_swarm_agent,
            prepare_swarm_integration,
            continue_swarm_integration,
            approve_swarm_merge,
            rollback_swarm_merge,
            abandon_swarm_integration,
            export_swarm_proof,
            update_conversation_settings,
            stop_manager_conversation,
            answer_clarification,
            confirm_verification_criterion,
            execute_manager_assignment,
            session_capacity,
            list_workspace_configurations,
            create_workspace_configuration,
            add_workspace_terminal,
            delete_workspace_terminal,
            rename_workspace_configuration,
            set_terminal_working_dir,
            delete_workspace_configuration,
            open_workspace_configuration,
            open_proofswarm_workspace,
            provider_settings,
            save_provider_credential,
            remove_provider_credential,
            remote_access_enable,
            remote_access_disable,
            remote_access_status,
            remote_access_create_pairing,
            remote_access_create_direct_pairing,
            remote_access_create_pairing_v2,
            remote_access_revoke_direct_device,
            plugin_state,
            connect_plugin,
            disconnect_plugin,
            set_plugin_agents,
            verify_plugin_connection,
            connect_custom_plugin,
            agent_gateways,
            configure_agent_gateway,
            remove_agent_gateway,
            list_project_directory,
            read_project_file,
            write_project_file,
            create_project_entry,
            rename_project_entry,
            delete_project_entry,
            attach_project_file,
            pick_attachment,
            authorize_media_source,
            open_browser_view,
            move_browser_view,
            hide_browser_view,
            close_browser_view,
            browser_history,
            set_design_picker,
            take_design_selection,
            automations_state,
            create_automation,
            update_automation,
            set_automation_enabled,
            delete_automation,
            run_automation_now,
            cancel_automation_run,
            automation_run_diff,
            automation_run_proof,
            approve_automation_run,
            discard_automation_run,
            proofcheck_state,
            start_proofcheck,
            rerun_proofcheck,
            cancel_proofcheck_run,
            delete_proofcheck_run,
            proofcheck_workspaces_state,
            create_proofcheck_workspace,
            refresh_proofcheck_workspace,
            delete_proofcheck_workspace,
            start_proofcheck_scan,
            cancel_proofcheck_scan,
            set_proofcheck_triage,
            proofstack_mcp::proofstack_mcp_start,
            proofstack_mcp::proofstack_mcp_status,
            proofstack_mcp::proofstack_mcp_stop,
            proofstack_mcp::proofstack_mcp_pending,
            proofstack_mcp::proofstack_mcp_approve,
            proofstack_mcp::proofstack_mcp_reject,
            proofstack_mcp::proofstack_mcp_request,
            proofstack_mcp::proofstack_mcp_outcomes,
            proofstack_mcp_planner::proofstack_mcp_plan,
            flagsmith_lab::flagsmith_lab_status,
            flagsmith_lab::flagsmith_lab_run,
            release_guard::release_guard_status,
            release_guard::release_guard_list,
            release_guard::release_guard_discover,
            release_guard::release_guard_environments,
            release_guard::release_guard_plan,
            release_guard::release_guard_repo,
            release_guard::release_guard_evaluate,
            release_guard::release_guard_propose,
            release_guard::release_guard_pending,
            release_guard::release_guard_approve,
            release_guard::release_guard_reject,
            release_guard::release_guard_history,
        ]))
        .setup(|app| {
            app.manage(file_access::FileGrants::default());
            flagsmith_lab::initialize(app.handle());
            if let Some(window) = app.get_webview_window("main") {
                let handle = app.handle().clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop {
                        paths, ..
                    }) = event
                    {
                        for path in paths {
                            if let Ok(canonical) =
                                handle.state::<file_access::FileGrants>().grant(path)
                            {
                                let _ = handle.asset_protocol_scope().allow_file(canonical);
                            }
                        }
                    }
                });
            }
            #[cfg(desktop)]
            {
                app.handle().plugin(tauri_plugin_process::init())?;
                app.handle()
                    .plugin(tauri_plugin_updater::Builder::new().build())?;
            }

            // The native menu is what makes ⌘Q (Quit), ⌘W (Close window) and
            // the Edit commands real in
            // every build, not only the bundled one. Without it a dev binary has
            // no responder for quit at all.
            if let Ok(menu) = tauri::menu::Menu::default(app.handle()) {
                let _ = app.set_menu(menu);
            }

            #[cfg(all(feature = "live-dev", target_os = "macos"))]
            live_dev::start(app);

            #[cfg(target_os = "macos")]
            if let Some(window) = app.get_webview_window("main") {
                let hidden_window = window.clone();
                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = hidden_window.hide();
                    }
                });
            }

            #[cfg(target_os = "macos")]
            if let Some(icon) = app.default_window_icon().cloned() {
                let show_item = tauri::menu::MenuItem::with_id(
                    app,
                    "show",
                    "Show FlagForge AI",
                    true,
                    None::<&str>,
                )?;
                let quit_item = tauri::menu::MenuItem::with_id(
                    app,
                    "quit",
                    "Quit FlagForge AI",
                    true,
                    None::<&str>,
                )?;
                let tray_menu = tauri::menu::Menu::with_items(app, &[&show_item, &quit_item])?;

                tauri::tray::TrayIconBuilder::new()
                    .menu(&tray_menu)
                    .icon(icon)
                    .icon_as_template(false)
                    .show_menu_on_left_click(false)
                    .tooltip("FlagForge AI")
                    .on_menu_event(|app, event| {
                        if event.id() == "show" {
                            show_main_window(app);
                        } else if event.id() == "quit" {
                            app.exit(0);
                        }
                    })
                    .on_tray_icon_event(|tray, event| {
                        if matches!(
                            event,
                            tauri::tray::TrayIconEvent::Click {
                                button: tauri::tray::MouseButton::Left,
                                button_state: tauri::tray::MouseButtonState::Up,
                                ..
                            }
                        ) {
                            show_main_window(tray.app_handle());
                        }
                    })
                    .build(app)?;
            }

            // Process handles live in managed state, not on a command's stack,
            // so every child can be found again at shutdown.
            app.manage(std::sync::Arc::new(session::SessionManager::default()));
            app.manage(agent_activity::ActivityManager::new());
            app.manage(std::sync::Arc::new(remote::events::EventHub::default()));
            app.manage(remote::supervisor::RemoteAccessController::default());
            app.manage(browser::BrowserState::default());
            app.manage(auth::AuthState::default());
            // The root is retained only for migrating pre-vault sessions; new
            // account tokens live in the native secure credential store.
            if let Ok(root) = app.path().app_data_dir() {
                auth::publish_root(&root);
                credentials::publish_root(&root);
            }
            // The resource sampler holds the process table between polls,
            // because CPU usage is a delta and a table built per call has
            // nothing to subtract from.
            app.manage(resources::ResourceSampler::new());
            // Detection resolves an agent's executable from what the user
            // configured, so the stored configuration is published before the
            // first window can ask for it.
            publish_provider_accounts(&app.handle().clone());
            // The one folder the usage capture may write into. Published here
            // so the launch path can find it without an AppHandle, the same way
            // account directories are.
            if let Ok(root) = app.path().app_data_dir() {
                usage::publish_capture_root(&root);
                // The plugin registry keeps its state and per-runtime MCP
                // config files under the same root, so the launch path can
                // find both without an AppHandle.
                plugins::publish_root(&root);
                computer_use::publish_root(&root);
                let _ = computer_use::ensure_daemon();
            }
            let agent_setup = app.handle().clone();
            tauri::async_runtime::spawn_blocking(move || publish_agent_overrides(&agent_setup));
            let remote_setup = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let Ok(root) = remote_setup.path().app_data_dir() else {
                    return;
                };
                if std::env::var(remote::relay_client::REMOTE_ACCESS_ENV)
                    .ok()
                    .is_some_and(|value| matches!(value.as_str(), "1" | "true" | "TRUE"))
                {
                    let config_root = root.clone();
                    if let Ok(result) = tauri::async_runtime::spawn_blocking(move || {
                        remote::relay_client::enable(&config_root, None, None)
                    })
                    .await
                    {
                        if let Err(error) = result {
                            eprintln!("Remote access stayed disabled: {error}");
                        }
                    }
                }
                let sessions = remote_setup
                    .state::<std::sync::Arc<session::SessionManager>>()
                    .inner()
                    .clone();
                let events = remote_setup
                    .state::<std::sync::Arc<remote::events::EventHub>>()
                    .inner()
                    .clone();
                let api =
                    std::sync::Arc::new(remote::RemoteApi::new(root.clone(), sessions, events));
                let token_app = remote_setup.clone();
                let supabase_access_token = tauri::async_runtime::spawn_blocking(move || {
                    token_app.state::<auth::AuthState>().access_token()
                })
                .await
                .ok()
                .flatten();
                if let Err(error) = remote_setup
                    .state::<remote::supervisor::RemoteAccessController>()
                    .start(root, api, supabase_access_token, remote_setup.clone())
                    .await
                {
                    eprintln!("Remote access startup failed: {error}");
                }
            });
            // Then watch what lands there. After the root is published, because
            // the watcher's first look is what it compares every later one to.
            watch_provider_usage(&app.handle().clone());
            // Automations survive a restart honestly: any run the previous
            // process abandoned is closed as failed before the scheduler that
            // could start a new one exists.
            let scheduler = app.handle().clone();
            recover_automations(&scheduler);
            // A ProofCheck run the previous process abandoned ends as failed
            // the same way — a run with no terminal state is the one outcome
            // the feature is not allowed to produce.
            recover_proofchecks(&scheduler);
            recover_proofcheck_scans(&scheduler);
            proofcheck_selftest(&scheduler);
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(AUTOMATION_TICK_MS));
                if AUTOMATION_SCHEDULER_EXIT.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                automation_scheduler_tick(&scheduler);
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::Focused(focused),
                ..
            } if label == "main" => {
                if let Some(activity) =
                    app.try_state::<std::sync::Arc<agent_activity::ActivityManager>>()
                {
                    activity.set_window_focused(focused);
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { .. } => show_main_window(app),
            // Quit (⌘Q, the menu, the dock) tears down what FlagForge AI started.
            tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
                // No Claude Code or Codex process FlagForge AI started outlives
                // it. Only sessions in FlagForge AI's own table are signalled.
                AUTOMATION_SCHEDULER_EXIT.store(true, std::sync::atomic::Ordering::Relaxed);
                USAGE_WATCH_EXIT.store(true, std::sync::atomic::Ordering::Relaxed);
                if let Some(controller) =
                    app.try_state::<remote::supervisor::RemoteAccessController>()
                {
                    controller.shutdown_detached();
                }
                computer_use::stop_daemon();
                #[cfg(all(feature = "live-dev", target_os = "macos"))]
                live_dev::stop(app);
                session_manager(app).shutdown();
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::PlanResult;
    use crate::testutil::TempDir;

    /* --- never type into a question ---
     *
     * These two fixtures are the real thing: what Codex and Claude Code
     * actually paint when they open in a folder they have not seen before,
     * escape codes and all. Both were captured from a live run, because both
     * defects they cover were invisible against invented output.
     */

    /// Codex's trust dialog. A TUI positions each run of text with a cursor
    /// escape rather than a space, so once the escapes are gone the words run
    /// together — which is why matching the literal phrase used to miss it.
    const CODEX_TRUST_DIALOG: &str = "\u{1b}[2;1H>You are in /tmp/demo\u{1b}[4;1HDo\u{1b}[4;4Hyou\u{1b}[4;8Htrust\u{1b}[4;14Hthe contents of this directory?\u{1b}[6;1H\u{1b}[7m 1. Yes, continue\u{1b}[0m\u{1b}[7;1H 2. No, quit\u{1b}[9;1HPress enter to continue";

    /// Claude Code's. It enters the alternate screen once the dialog is done,
    /// which is the exact boundary `tail_of` cuts at.
    const CLAUDE_TRUST_DIALOG: &str = "\u{1b}[1;1HQuick\u{1b}[1;7Hsafety\u{1b}[1;14Hcheck:\u{1b}[2;1HIs this a project you created or one you trust?\u{1b}[4;1H\u{1b}[7m 1. Yes, I trust this folder\u{1b}[0m\u{1b}[5;1H 2. No, exit\u{1b}[7;1HEnter to confirm \u{1b}[38;5;8m· Esc to cancel";

    fn test_swarm_message(id: &str, swarm_id: &str, created_at: u64) -> swarm::AgentMessage {
        swarm::AgentMessage {
            id: id.into(),
            swarm_id: swarm_id.into(),
            sender_agent_id: None,
            user_origin: true,
            recipient_agent_ids: Vec::new(),
            message_type: swarm::AgentMessageType::StatusUpdate,
            subject: String::new(),
            content: id.into(),
            related_task_ids: Vec::new(),
            related_criterion_ids: Vec::new(),
            priority: swarm::MessagePriority::Normal,
            created_at,
            acknowledged_at: None,
            version: 1,
            content_hash: id.into(),
            hop_count: 0,
            delivery_state: "recorded".into(),
            delivered_recipient_ids: Vec::new(),
        }
    }

    #[test]
    fn swarm_history_pages_are_bounded_ordered_and_run_scoped() {
        let stored = vec![
            test_swarm_message("m1", "s1", 1),
            test_swarm_message("other", "s2", 2),
            test_swarm_message("m2", "s1", 3),
            test_swarm_message("m3", "s1", 4),
            test_swarm_message("m4", "s1", 5),
        ];
        let page = swarm_message_history_page(&stored, "s1", "m4", 2).unwrap();
        assert_eq!(
            page.iter()
                .map(|entry| entry.message.id.as_str())
                .collect::<Vec<_>>(),
            vec!["m2", "m3"]
        );
        assert!(swarm_message_history_page(&stored, "s1", "other", 2).is_err());

        let mut huge = test_swarm_message("huge", "s1", 6);
        huge.content = "x".repeat(DASHBOARD_MESSAGE_PREVIEW + 1_000);
        let preview = dashboard_message(&huge);
        assert!(preview.content_truncated);
        assert_eq!(
            preview.message.content.chars().count(),
            DASHBOARD_MESSAGE_PREVIEW
        );
        assert_eq!(
            huge.content.chars().count(),
            DASHBOARD_MESSAGE_PREVIEW + 1_000
        );
        assert_eq!(
            swarm_message_full_content(std::slice::from_ref(&huge), "s1", "huge").unwrap(),
            huge.content
        );
    }

    #[test]
    fn dashboard_history_is_capped_with_stable_metadata_and_tie_ordering() {
        let stored: Vec<_> = (0..301)
            .rev()
            .map(|index| test_swarm_message(&format!("m{index:04}"), "s1", 7))
            .collect();
        let (tail, metadata) = swarm_message_tail(&stored, "s1");
        assert_eq!(tail.len(), DASHBOARD_MESSAGE_LIMIT);
        assert_eq!(tail.first().unwrap().message.id, "m0151");
        assert_eq!(tail.last().unwrap().message.id, "m0300");
        assert_eq!(metadata.total_count, 301);
        assert_eq!(metadata.older_count, 151);
        assert!(metadata.has_older);
        assert_eq!(
            metadata.next_before,
            Some(SwarmMessageCursor {
                created_at: 7,
                id: "m0151".into(),
            })
        );
        let page = swarm_message_history_page(&stored, "s1", "m0300", usize::MAX).unwrap();
        assert_eq!(page.len(), MESSAGE_HISTORY_PAGE_LIMIT);
        assert_eq!(page.first().unwrap().message.id, "m0150");
        assert_eq!(page.last().unwrap().message.id, "m0299");
        let one = swarm_message_history_page(&stored, "s1", "m0001", 0).unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].message.id, "m0000");

        let encoded = serde_json::to_value(&metadata).unwrap();
        assert_eq!(encoded["totalCount"], 301);
        assert_eq!(encoded["nextBefore"]["createdAt"], 7);
    }

    #[test]
    fn bounded_tail_keeps_lifetime_routes_and_sender_counts() {
        let mut stored: Vec<_> = (0..DASHBOARD_MESSAGE_LIMIT + 10)
            .map(|index| test_swarm_message(&format!("noise{index:04}"), "s1", index as u64 + 2))
            .collect();
        let mut oldest = test_swarm_message("oldest-route", "s1", 1);
        oldest.sender_agent_id = Some("agent-a".into());
        oldest.recipient_agent_ids = vec!["agent-b".into()];
        stored.push(oldest);
        let mut newest = test_swarm_message("newest-route", "s1", 10_000);
        newest.sender_agent_id = Some("agent-b".into());
        newest.recipient_agent_ids = vec!["agent-a".into()];
        stored.push(newest);
        let known = ["agent-a".to_string(), "agent-b".to_string()]
            .into_iter()
            .collect();
        let all = sorted_swarm_messages(&stored, "s1");
        let (routes, sent) = swarm_message_activity(&all, &known);
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].from_agent_id, "agent-b");
        assert_eq!(routes[0].to_agent_id, "agent-a");
        assert_eq!(sent.get("agent-a"), Some(&1));
        assert_eq!(sent.get("agent-b"), Some(&1));
        let (tail, metadata) = swarm_message_tail(&stored, "s1");
        assert_eq!(tail.len(), DASHBOARD_MESSAGE_LIMIT);
        assert!(metadata.has_older);
        assert!(!tail
            .iter()
            .any(|message| message.message.id == "oldest-route"));
    }

    #[test]
    fn squad_text_limits_accept_boundaries_and_reject_one_character_over() {
        assert!(validate_squad_limits(
            &"n".repeat(MAX_SQUAD_NAME_CHARS),
            &"m".repeat(MAX_SQUAD_MISSION_CHARS),
            MAX_CONTEXT_ITEMS,
        )
        .is_ok());
        assert!(
            validate_squad_limits(&"n".repeat(MAX_SQUAD_NAME_CHARS + 1), "mission", 0,).is_err()
        );
        assert!(
            validate_squad_limits("name", &"m".repeat(MAX_SQUAD_MISSION_CHARS + 1), 0,).is_err()
        );
        assert!(validate_squad_limits("name", "mission", MAX_CONTEXT_ITEMS + 1).is_err());
        // Limits count human characters, not UTF-8 bytes.
        assert!(validate_squad_limits(&"é".repeat(MAX_SQUAD_NAME_CHARS), "mission", 0).is_ok());
    }

    #[test]
    fn board_deletion_removes_only_the_validated_run_directory() {
        let project = TempDir::new("board-delete-project");
        let target = project.path().join(".proofstack/swarm/run-target/boards");
        let sibling = project.path().join(".proofstack/swarm/run-sibling/boards");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::write(target.join("notes.md"), "target").unwrap();
        fs::write(sibling.join("notes.md"), "sibling").unwrap();

        remove_squad_boards(project.path(), &target).unwrap();

        assert!(!target.parent().unwrap().exists());
        assert_eq!(
            fs::read_to_string(sibling.join("notes.md")).unwrap(),
            "sibling"
        );
    }

    #[cfg(unix)]
    #[test]
    fn board_deletion_rejects_a_symlink_escape_without_touching_its_target() {
        let project = TempDir::new("board-delete-link-project");
        let outside = TempDir::new("board-delete-link-outside");
        let managed = project.path().join(".proofstack/swarm");
        fs::create_dir_all(&managed).unwrap();
        fs::create_dir_all(outside.path().join("boards")).unwrap();
        fs::write(outside.path().join("boards/keep.md"), "keep").unwrap();
        std::os::unix::fs::symlink(outside.path(), managed.join("run-link")).unwrap();

        let stored = managed.join("run-link/boards");
        assert!(remove_squad_boards(project.path(), &stored).is_err());
        assert_eq!(
            fs::read_to_string(outside.path().join("boards/keep.md")).unwrap(),
            "keep"
        );
    }

    #[cfg(unix)]
    #[test]
    fn exact_artifact_deletion_unlinks_a_child_symlink_and_preserves_siblings() {
        let managed = TempDir::new("artifact-delete-managed");
        let outside = TempDir::new("artifact-delete-outside");
        let sibling = managed.path().join("sibling");
        fs::create_dir_all(&sibling).unwrap();
        fs::write(sibling.join("keep"), "sibling").unwrap();
        fs::write(outside.path().join("keep"), "outside").unwrap();
        let link = managed.path().join("request_a");
        std::os::unix::fs::symlink(outside.path(), &link).unwrap();

        let target = exact_artifact_removal(managed.path(), link.clone(), "test artifact")
            .unwrap()
            .unwrap();
        assert!(matches!(target.kind, ExactArtifactKind::FileOrLink));
        remove_exact_artifact(&target).unwrap();

        assert!(fs::symlink_metadata(link).is_err());
        assert_eq!(
            fs::read_to_string(outside.path().join("keep")).unwrap(),
            "outside"
        );
        assert_eq!(fs::read_to_string(sibling.join("keep")).unwrap(), "sibling");
    }

    #[test]
    fn a_trust_dialog_is_recognised_through_the_terminals_own_layout() {
        for (name, dialog) in [
            ("codex", CODEX_TRUST_DIALOG),
            ("claude code", CLAUDE_TRUST_DIALOG),
        ] {
            let screen = prompt_window(&tail_of(dialog));
            assert!(
                awaiting_person(&screen),
                "{name}'s trust dialog was not recognised, so an assignment would be typed into it"
            );
        }
    }

    #[test]
    fn a_codebase_that_talks_about_prompts_does_not_gate_the_agent_reading_it() {
        // The case that put four of five agents into `needs permission` while
        // every one of them was working: a squad pointed at FlagForge AI's own
        // source, printing the file that lists the phrases a prompt is
        // recognised by. A gated agent is not parsed, not briefed and not
        // delivered to, so the operator's messages queued behind a dialog that
        // was never on screen — which is why "tell builder-1 to stop
        // everything" did nothing.
        let reading_this_file = format!(
            "{}\n{}\n{}",
            "const PERMISSION_MARKERS: &[&str] = &[",
            r#"    "do you trust", "trust this folder", "do you want to", "allow this","#,
            r#"    "permission to", "approve this","#,
        );
        assert!(
            !awaiting_person(&prompt_window(&reading_this_file)),
            "an agent reading a list of prompt phrases gated itself on it"
        );

        // A grep hit, a diff and a docstring are all the same shape: the
        // question with no answer drawn under it.
        for prose in [
            "// Ask the caller: do you want to keep the retry budget here?",
            "The dialog reads \"Do you want to proceed\" and we must never answer it.",
            "docs/permissions.md:12: you need permission to write outside the board",
        ] {
            assert!(
                !awaiting_person(&prompt_window(prose)),
                "prose was read as a live prompt: {prose}"
            );
        }

        // And the discrimination is the choices, not the length: the same
        // sentence with a CLI's answers under it is a real prompt.
        assert!(awaiting_person(&prompt_window(
            "Do you want to proceed?\n 1. Yes\n 2. No, tell Claude what to do differently"
        )));
    }

    #[test]
    fn a_trust_dialog_buried_under_a_first_polls_repaint_is_still_recognised() {
        // The first poll after launch is the CLI's whole startup: tens of
        // thousands of characters of repaint. The dialog is near the *start* of
        // it, and the screen tail is the end — so a check that only looks at
        // the tail declares the pane ready and the mission gets typed into
        // "1. Yes, continue / 2. No, quit". That is a squad that silently does
        // nothing, which is exactly what a real five-agent run produced.
        let busy: String = "starting MCP servers (3/4) \u{b7} Roblox_Studio ".repeat(400);
        let first_poll = format!("{CODEX_TRUST_DIALOG}{busy}");

        assert!(
            !awaiting_person(&prompt_window(&tail_of(&first_poll))),
            "the fixture no longer buries the dialog, so it proves nothing"
        );
        // An agent that has never been briefed has said nothing, so it cannot
        // be quoting a prompt back at us: the whole buffer is the CLI's own
        // startup and every marker in it is real.
        assert!(
            awaiting_person(&first_poll),
            "an unbriefed agent's trust dialog was missed, so it would be briefed into the prompt"
        );

        // And the reason the narrow check exists still holds once briefed: an
        // agent writing this in a report must not wedge itself.
        let report = format!(
            "{}{}",
            "I checked whether the caller should ask: do you want to keep the retry? ",
            "starting MCP servers (3/4)".repeat(200)
        );
        assert!(
            !awaiting_person(&prompt_window(&tail_of(&report))),
            "an agent's own prose was read as a prompt"
        );
    }

    #[test]
    fn a_phrase_split_across_cursor_moves_still_matches() {
        // The single reason the old check failed on both real CLIs.
        assert!(output_mentions("doyouwantto proceed", &["do you want to"]));
        assert!(output_mentions("Do You  Want\nTo", &["do you want to"]));
        assert!(!output_mentions(
            "nothing of the sort here",
            PERMISSION_MARKERS
        ));
    }

    #[test]
    fn an_answered_dialog_stops_blocking_once_it_is_off_screen() {
        // Claude Code clears into the alternate screen after the answer, so
        // everything before the clear is history rather than what is on screen.
        let cleared = "\u{1b}[?1049h\u{1b}[2J\u{1b}[1;1HWelcome back. Try \"write a test\"";
        let after_answer = format!("{CLAUDE_TRUST_DIALOG}{cleared}");
        assert!(!output_mentions(
            &tail_of(&after_answer),
            PERMISSION_MARKERS
        ));

        // Codex repaints in place and never clears, so only the current screen
        // is read — otherwise a dialog answered ten minutes ago would block the
        // plan forever.
        let busy: String = "starting MCP servers (3/4) · Roblox_Studio ".repeat(80);
        let after_repaint = format!("{CODEX_TRUST_DIALOG}{busy}");
        assert!(
            !output_mentions(&tail_of(&after_repaint), PERMISSION_MARKERS),
            "an answered dialog kept blocking because scrollback was read as the screen"
        );
    }

    #[test]
    fn a_sign_in_prompt_is_treated_the_same_way() {
        let screen = tail_of("\u{1b}[1;1HPlease\u{1b}[1;8Hlog\u{1b}[1;12Hin to continue");
        assert!(output_mentions(&screen, AUTH_MARKERS));
    }

    #[test]
    fn rejects_relative_paths() {
        assert!(validate_project_path("some/relative/dir").is_err());
    }

    #[test]
    fn rejects_empty_paths() {
        assert!(validate_project_path("   ").is_err());
    }

    #[test]
    fn rejects_missing_folders() {
        assert!(validate_project_path("/definitely/not/here/proofstack").is_err());
    }

    #[test]
    fn rejects_files() {
        let dir = TempDir::new("validate-file");
        let file = dir.path().join("a.txt");
        fs::write(&file, "x").unwrap();

        assert!(validate_project_path(&file.to_string_lossy()).is_err());
    }

    #[test]
    fn accepts_a_readable_folder() {
        let dir = TempDir::new("validate-ok");

        assert!(validate_project_path(&dir.path().to_string_lossy()).is_ok());
    }

    /// Creating a workspace configuration is a ProofStack-only change. It reads
    /// the folder to detect languages and Git state, and writes nothing at all —
    /// no config file, no marker, no `.proofstack` directory.
    #[test]
    fn creating_a_workspace_configuration_never_writes_into_the_project() {
        let dir = TempDir::new("wsc-untouched");
        fs::write(dir.path().join("package.json"), r#"{"name":"alpha"}"#).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src").join("main.ts"), "export {};").unwrap();

        let snapshot = |root: &Path| -> Vec<(String, Vec<u8>)> {
            let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
            let mut queue = vec![root.to_path_buf()];
            while let Some(current) = queue.pop() {
                for entry in fs::read_dir(&current).unwrap().flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        queue.push(path.clone());
                        entries.push((path.to_string_lossy().into_owned(), Vec::new()));
                    } else {
                        entries.push((
                            path.to_string_lossy().into_owned(),
                            fs::read(&path).unwrap(),
                        ));
                    }
                }
            }
            entries.sort();
            entries
        };

        let before = snapshot(dir.path());

        // Everything `create_workspace_configuration` does to the folder: it
        // validates the path and detects the project. The workspace itself is
        // saved in app data, which is a different tree entirely.
        let canonical = validate_project_path(&dir.path().to_string_lossy()).unwrap();
        let detection = detect_project(&canonical);
        let mut workspace = records::Workspace::default();
        let project_id = records::touch_project(
            &mut workspace,
            &canonical.to_string_lossy(),
            "alpha",
            Some(detection),
        );
        let draft: workspaces::WorkspaceDraft = serde_json::from_value(serde_json::json!({
            "name": "alpha — Eight-pane build",
            "layout": {
                "presetId": "dual-runtime-team", "rows": 2, "columns": 4,
                "terminalCount": 8, "custom": false, "paneSizes": []
            },
            "terminals": [
                {"runtimeId": "claude-code"}, {"runtimeId": "claude-code"},
                {"runtimeId": "claude-code"}, {"runtimeId": "claude-code"},
                {"runtimeId": "codex-cli"}, {"runtimeId": "codex-cli"},
                {"runtimeId": "codex-cli"}, {"runtimeId": "codex-cli"}
            ]
        }))
        .unwrap();

        let created = workspaces::create(&mut workspace, &project_id, &draft).unwrap();

        assert_eq!(created.terminals.len(), 8);
        assert!(created
            .terminals
            .iter()
            .all(|terminal| !terminal.auto_start));
        assert_eq!(snapshot(dir.path()), before, "the project folder changed");
    }

    /// Saving a grid resolves no executable. A runtime id only becomes a program
    /// at launch, and only through the readiness check `plan_launch` enforces.
    #[test]
    fn a_saved_runtime_id_is_still_re_checked_at_launch() {
        let dir = TempDir::new("wsc-launch");
        let path = dir.path().to_string_lossy().into_owned();

        let not_ready = |runtime_id: &str| {
            runtime::detect_one(runtime_id).map(|mut detection| {
                detection.readiness = runtime::RuntimeReadiness::AuthenticationRequired;
                detection
            })
        };

        let refused = session::plan_launch(
            "prj_1",
            Some(&path),
            "claude-code",
            &not_ready,
            &|path| validate_project_path(path),
            &[],
            None,
        );
        assert!(refused.is_err());

        // And an id that was never a runtime cannot become one.
        assert!(session::plan_launch(
            "prj_1",
            Some(&path),
            "not-a-runtime",
            &runtime::detect_one,
            &|path| validate_project_path(path),
            &[],
            None,
        )
        .is_err());
    }

    /// The renderer reads these exact keys. If a Rust field is renamed without
    /// updating `src/types.ts`, this fails before the UI silently shows nothing.
    #[test]
    fn the_plan_payload_matches_the_typescript_contract() {
        let dir = TempDir::new("boundary");
        fs::write(
            dir.path().join("package.json"),
            r#"{"dependencies":{"react":"19"},"scripts":{"build":"vite build","test":"vitest"}}"#,
        )
        .unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(
            dir.path().join("src").join("Settings.tsx"),
            "export function SettingsToggle() { return null; }",
        )
        .unwrap();

        let root = validate_project_path(&dir.path().to_string_lossy()).unwrap();
        let prompt = "add a dark mode toggle to settings";
        let project_context = context::build(&root, prompt, &ContextLimits::default());
        let classification = classify::classify(prompt, &project_context);
        let decision = classify::route(
            &classification,
            prompt,
            &project_context,
            &ModelCatalog::builtin(),
        );
        let request = crate::testutil::task_request(
            &project_context.project_path,
            prompt,
            TaskStatus::Planned,
        );
        let plan = plan::generate(&request, &project_context, &classification, &decision);

        let json = serde_json::to_value(PlanResult {
            task_request: request,
            context: project_context,
            classification,
            decision,
            plan,
        })
        .unwrap();

        let has = |value: &serde_json::Value, keys: &[&str]| {
            for key in keys {
                assert!(value.get(key).is_some(), "missing key `{key}` in {value:?}");
            }
        };

        has(
            &json,
            &[
                "taskRequest",
                "context",
                "classification",
                "decision",
                "plan",
            ],
        );
        has(
            &json["taskRequest"],
            &[
                "id",
                "projectPath",
                "prompt",
                "createdAt",
                "updatedAt",
                "status",
            ],
        );
        has(
            &json["context"],
            &[
                "projectPath",
                "projectName",
                "languages",
                "frameworks",
                "git",
                "importantFiles",
                "limitedFileTree",
                "treeTruncated",
                "likelyBuildCommands",
                "likelyTestCommands",
                "relevantFiles",
                "contextWarnings",
                "totalEntriesScanned",
                "isLargeProject",
                "relevanceConfidenceLow",
                "totalContextChars",
                "contextLimitReached",
                "limits",
            ],
        );
        has(
            &json["context"]["git"],
            &[
                "isRepository",
                "currentBranch",
                "headCommitShort",
                "hasUncommittedChanges",
                "stagedFileCount",
                "modifiedFileCount",
                "untrackedFileCount",
                "conflictedFileCount",
                "changedFilesPreview",
                "repositoryWarnings",
            ],
        );
        has(
            &json["context"]["limits"],
            &[
                "maxReadBytes",
                "maxFilesWithContent",
                "maxExcerptChars",
                "maxTotalContextChars",
                "maxChangedFilesPreview",
            ],
        );
        has(
            &json["classification"],
            &[
                "complexity",
                "confidence",
                "reasons",
                "estimatedAffectedFiles",
                "sensitiveAreas",
                "touchesSensitiveArea",
            ],
        );
        has(
            &json["decision"],
            &[
                "selectedTier",
                "selectedProviderId",
                "selectedModelId",
                "complexity",
                "reasons",
                "confidence",
                "sourceExcerptCharacters",
                "estimatedCompleteContextCharacters",
                "fallbackTier",
                "fallbackProviderId",
                "fallbackModelId",
                "upgradeConditions",
            ],
        );
        has(
            &json["plan"],
            &[
                "id",
                "taskRequestId",
                "summary",
                "assumptions",
                "likelyAffectedAreas",
                "implementationSteps",
                "acceptanceCriteria",
                "risks",
                "verificationStrategy",
                "selectedModelTier",
                "generatedAt",
                "changedFiles",
                "notices",
                "isMock",
            ],
        );
        has(
            &json["plan"]["acceptanceCriteria"][0],
            &["id", "statement", "howToVerify"],
        );
        has(
            &json["plan"]["implementationSteps"][0],
            &["order", "title", "detail", "area"],
        );
        has(
            &json["plan"]["risks"][0],
            &["id", "description", "severity", "mitigation"],
        );
        has(&json["plan"]["likelyAffectedAreas"][0], &["path", "reason"]);
        has(
            &json["context"]["relevantFiles"][0],
            &[
                "relativePath",
                "reasons",
                "relevanceScore",
                "language",
                "sizeBytes",
                "contentPreview",
                "contentTruncated",
                "startLine",
                "endLine",
                "warnings",
            ],
        );
        has(
            &json["context"]["limitedFileTree"][0],
            &["path", "name", "isDirectory", "depth"],
        );

        assert_eq!(json["plan"]["changedFiles"].as_array().unwrap().len(), 0);
        assert_eq!(json["taskRequest"]["status"], "planned");
        assert!(matches!(
            json["decision"]["selectedTier"].as_str(),
            Some("economy" | "balanced" | "advanced")
        ));
        assert!(matches!(
            json["classification"]["complexity"].as_str(),
            Some("low" | "medium" | "high")
        ));
    }

    /* --- direct squad --- */

    fn member(role: &str) -> SquadMemberSpec {
        SquadMemberSpec {
            role: role.to_string(),
            runtime_id: "claude-code".to_string(),
            model_id: None,
        }
    }

    /// The roster of one of the wizard's presets, in its launch order.
    fn preset(builders: usize, scouts: usize, reviewers: usize) -> Vec<SquadMemberSpec> {
        let mut members = vec![member("coordinator")];
        members.extend(std::iter::repeat_with(|| member("builder")).take(builders));
        members.extend(std::iter::repeat_with(|| member("scout")).take(scouts));
        members.extend(std::iter::repeat_with(|| member("reviewer")).take(reviewers));
        members
    }

    #[test]
    fn every_preset_launches_and_only_one_coordinator_leads_it() {
        // Squad, Team, Platoon — 5, 10 and 15. Pinning Rust to the Squad's own
        // counts was what refused the two larger ones after the wizard offered
        // them, so all three are checked here rather than the shipped one.
        for (builders, scouts, reviewers, size) in [(2, 1, 1, 5), (5, 2, 2, 10), (8, 3, 3, 15)] {
            let roster = preset(builders, scouts, reviewers);
            assert_eq!(roster.len(), size);
            assert_eq!(squad_roles(&roster).unwrap().len(), size);
        }

        let squad = [
            member("coordinator"),
            member("builder"),
            member("builder"),
            member("scout"),
            member("reviewer"),
        ];
        assert_eq!(
            squad_roles(&squad).unwrap(),
            vec![
                manager::ManagerRole::Coordinator,
                manager::ManagerRole::GeneralBuilder,
                manager::ManagerRole::GeneralBuilder,
                manager::ManagerRole::Scout,
                manager::ManagerRole::Reviewer,
            ]
        );
        // Order is the wizard's, and handles follow it rather than the table.
        let shuffled = [
            member("builder"),
            member("reviewer"),
            member("coordinator"),
            member("scout"),
            member("Builder"),
        ];
        assert_eq!(
            swarm::assign_handles(&squad_roles(&shuffled).unwrap()),
            vec![
                "builder-1",
                "reviewer-1",
                "coordinator-1",
                "scout-1",
                "builder-2"
            ]
        );

        // Everything that is not a launchable roster, refused before anything
        // is spawned.
        for wrong in [
            // Two coordinators is two plans for one mission.
            vec![
                member("coordinator"),
                member("coordinator"),
                member("builder"),
                member("scout"),
                member("reviewer"),
            ],
            // Nobody to do the building.
            vec![member("coordinator"), member("scout"), member("reviewer")],
            // No coordinator at all.
            vec![member("builder"), member("reviewer")],
            // One agent is one PTY, and the roster cannot exceed this machine's capacity.
            preset(workspaces::max_terminals() as usize + 1, 0, 0),
            vec![member("integration-agent")],
            vec![],
        ] {
            assert!(squad_roles(&wrong).is_err(), "{wrong:?} was accepted");
        }
    }

    #[test]
    fn boards_are_created_under_the_chosen_directory_and_nowhere_else() {
        let dir = TempDir::new("squad-boards");
        let handles = vec!["coordinator-1".to_string(), "builder-1".to_string()];
        let (root, boards) = create_squad_boards(dir.path(), "payments-api", &handles).unwrap();

        let expected = fs::canonicalize(dir.path())
            .unwrap()
            .join(".proofstack")
            .join("swarm")
            .join("payments-api")
            .join("boards");
        assert_eq!(PathBuf::from(&root), expected);
        assert_eq!(boards.len(), 2);
        for (board, handle) in boards.iter().zip(&handles) {
            let board = PathBuf::from(board);
            assert!(board.is_dir(), "{handle} has no board");
            assert!(board.starts_with(&expected));
            assert!(board.ends_with(handle));
        }

        // Nothing that is not a plain name gets to become a path component.
        // The slug and handle rules make these unreachable today; the check is
        // what has to hold if either rule is ever loosened.
        for hostile in ["..", "../escape", "a/b", "", "-leading"] {
            assert!(
                create_squad_boards(dir.path(), hostile, &handles).is_err(),
                "{hostile} was accepted as a folder name"
            );
            assert!(
                create_squad_boards(dir.path(), "ok", &[hostile.to_string()]).is_err(),
                "{hostile} was accepted as a handle"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn boards_refuse_to_land_outside_the_directory_through_a_symlink() {
        // The case the string checks cannot see: every component is a plain
        // name, but `.proofstack` itself points somewhere else, so five agents
        // would be told to write outside the folder the operator chose.
        let dir = TempDir::new("squad-boards-symlink");
        let outside = TempDir::new("squad-boards-outside");
        std::os::unix::fs::symlink(outside.path(), dir.path().join(".proofstack")).unwrap();

        let error =
            create_squad_boards(dir.path(), "demo", &["coordinator-1".to_string()]).unwrap_err();
        assert!(error.contains("outside the chosen directory"), "{error}");

        // And it refused before it built anything there. Creating the whole
        // chain first and checking afterwards left `swarm/<slug>/boards` in
        // somebody else's folder on every refused launch.
        assert_eq!(
            fs::read_dir(outside.path()).unwrap().count(),
            0,
            "the refused launch still created folders outside the directory"
        );
    }

    /// The status bar's usage poll, driven over the real IPC.
    ///
    /// The unit tests cover what `usage.rs` reads; this covers the seam between
    /// the two languages, which is the part no amount of Rust testing reaches:
    /// the command has to be registered, and `providerId` off the wire has to
    /// land in `provider_id`. Get either wrong and every meter silently falls
    /// back to a dash — which is exactly what a working build looks like on a
    /// machine with no quota to report.
    #[test]
    fn the_status_bar_can_call_provider_usage_across_the_ipc() {
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![provider_usage])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();

        // Kimi publishes nothing, so the answer is a definite null — which is
        // what makes this a test of the wiring rather than of the machine it
        // happens to run on.
        let response = tauri::test::get_ipc_response(
            &webview,
            tauri::webview::InvokeRequest {
                cmd: "provider_usage".into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: serde_json::json!({ "providerId": "kimi-cli" }).into(),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .expect("the status bar's usage poll reached the command");

        assert_eq!(
            response
                .deserialize::<Option<usage::UsageSample>>()
                .unwrap(),
            None
        );
    }

    /// The other half of that seam: the reading the watcher pushes.
    ///
    /// The same failure mode as the poll, and quieter. A `provider_id` that
    /// reaches the renderer under that name matches no meter, so every pushed
    /// reading is discarded and the bar falls back to its minute timer — which
    /// looks exactly like the bug this was written to fix.
    #[test]
    fn a_pushed_reading_names_its_provider_the_way_the_status_bar_reads_it() {
        let body = serde_json::to_value(UsageUpdate {
            provider_id: agents::AGENT_CLAUDE_CODE.to_string(),
            sample: Some(usage::UsageSample {
                windows: vec![usage::UsageWindow {
                    key: "five_hour".into(),
                    percent_used: 7.4,
                    resets_at: Some(100),
                    window_minutes: Some(300),
                }],
                captured_at: Some("2026-08-06T23:34:01Z".into()),
            }),
        })
        .unwrap();

        assert_eq!(body["providerId"], "claude-code");
        assert_eq!(body["sample"]["windows"][0]["percentUsed"], 7.4);
        assert_eq!(body["sample"]["windows"][0]["windowMinutes"], 300);
        assert_eq!(body["sample"]["capturedAt"], "2026-08-06T23:34:01Z");

        // And a provider that stopped reporting pushes an explicit nothing, so
        // the meter can say why rather than hold a number that has stopped
        // being true.
        let empty = serde_json::to_value(UsageUpdate {
            provider_id: agents::AGENT_CODEX_CLI.to_string(),
            sample: None,
        })
        .unwrap();
        assert_eq!(empty["sample"], serde_json::Value::Null);

        // Every watched provider is one the renderer draws a meter for.
        for provider in usage::WATCHED_PROVIDERS {
            assert!(
                agents::manifest(provider).is_some(),
                "{provider} is watched but is not an agent"
            );
        }
    }

    /// What the watcher chooses to push, and what it chooses to sit on.
    ///
    /// Both halves matter and they fail in opposite directions. Sit on too
    /// much and the meter is the stale thing this was written to fix. Push too
    /// much and the status bar re-renders every second for as long as a pane is
    /// open — which it would, because Claude Code's status line runs about once
    /// a second and rewrites the same percentages with a new timestamp. That
    /// was not a guess: it is what the running app did before this gate.
    #[test]
    fn the_watcher_pushes_a_number_that_moved_and_nothing_else() {
        let dir = TempDir::new("usage-watch");
        let source = dir.path().join("claude-status.json");

        // Standing in for the capture file, so the stamps are real ones.
        let write = |bytes: &str| {
            fs::write(&source, bytes).unwrap();
            usage::stamp_of(&source)
        };
        let sample = |percent: f64, captured: &str| {
            Some(usage::UsageSample {
                windows: vec![usage::UsageWindow {
                    key: "five_hour".into(),
                    percent_used: percent,
                    resets_at: Some(100),
                    window_minutes: Some(300),
                }],
                captured_at: Some(captured.to_string()),
            })
        };

        let stamp = write("first");
        let mut watched = WatchedSource {
            provider_id: agents::AGENT_CLAUDE_CODE,
            stamp,
            windows: sample(7.0, "t0").map(|sample| sample.windows),
        };

        // Nothing written: not even a read, let alone a push.
        assert!(watched
            .advance(stamp, || panic!("an untouched source was parsed"))
            .is_none());

        // Written, but it says what it said. The timestamp moved and the
        // number did not, so there is nothing for the bar to redraw.
        let rewritten = write("second — same quota, later timestamp");
        assert!(watched.advance(rewritten, || sample(7.0, "t1")).is_none());

        // The number moved. This is the whole point.
        let moved = write("third — the quota actually moved");
        assert_eq!(
            watched
                .advance(moved, || sample(9.5, "t2"))
                .expect("a moved number was not pushed")
                .expect("a reading")
                .windows[0]
                .percent_used,
            9.5
        );

        // And a source that stops reporting pushes that, so the meter can say
        // why rather than keep showing a number that has stopped being true.
        let gone = write("fourth — no quota block at all");
        assert_eq!(watched.advance(gone, || None), Some(None));
    }
}
