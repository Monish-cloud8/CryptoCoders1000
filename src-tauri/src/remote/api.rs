//! Transport-neutral FlagForge AI backend facade.
//!
//! No method here calls a Tauri command. Tauri and a future relay can construct
//! this facade with the same app-data root, live session manager, and event hub.

use super::errors::{RemoteError, RemoteResult};
use super::events::{EventHub, EventType};
use super::types::{
    AgentEventSummary, AgentProviderInfo, AgentRunSummary, Conversation, ConversationMessage,
    ConversationMessageRole, ProjectSessionList, ProjectSummary, RemoteAttentionItem,
    RemoteAttentionOption, RemoteAutomationPermissions, RemoteAutomationProof,
    RemoteAutomationProofCheck, RemoteAutomationProofFile, RemoteAutomationRecord,
    RemoteAutomationRun, RemoteAutomationSchedule, RemoteAutomationStats,
    RemoteAutomationTimelineEvent, RemoteAutomationsState, RemoteGitActionResult, RemoteGitCommit,
    RemoteGitDiff, RemoteGitStatus, RemotePluginConnection, RemotePluginEntry, RemotePluginsState,
    RemoteProofCheckFinding, RemoteProofCheckProfile, RemoteProofCheckScan,
    RemoteProofCheckWorkspace, RemoteProviderStatus, RemoteRuntimeModel, RemoteRuntimeModelEffort,
    RemoteRuntimeModelsState, RemoteSkill, RemoteSkillAvailability, RemoteSkillConflict,
    RemoteSkillsList, RemoteSwarmAgent, RemoteSwarmDashboard, RemoteSwarmMessage, RemoteSwarmRun,
    RemoteSwarmTask, RemoteTokenActivityProvider, RemoteTokenActivityRecord,
    RemoteTokenActivitySnapshot, RemoteWorkspaceLayout, RemoteWorkspaceSummary,
    RemoteWorkspaceTerminal, RuntimeSessionSummary, SessionDetail, SessionTarget,
};
use crate::agent_chat;
use crate::credentials::redact;
use crate::files;
use crate::records;
use crate::session::{self, SessionManager};
use crate::store::now_millis;
use std::io::Read;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::process::Command;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Shared with the existing Tauri workspace transaction. Agent chat writes and
/// future remote writes therefore cannot overwrite a desktop write in flight.
static WORKSPACE_WRITE: Mutex<()> = Mutex::new(());

/// Leave room for the JSON envelope and relay framing. The editor refuses
/// larger files rather than silently truncating a buffer that could later be
/// saved over a newer file.
const MAX_REMOTE_PAYLOAD_TEXT_BYTES: usize = 180 * 1024;
const MAX_REMOTE_AUTOMATIONS: usize = 200;
const MAX_REMOTE_AUTOMATION_RUNS: usize = 200;
const MAX_REMOTE_AUTOMATION_TIMELINE: usize = 100;
const MAX_REMOTE_AUTOMATION_CHECKS: usize = 32;
const MAX_REMOTE_AUTOMATION_FILES: usize = 200;
const MAX_REMOTE_TOKEN_RECORDS: usize = 2_000;
const MAX_REMOTE_SKILLS: usize = 128;
const MAX_REMOTE_SKILL_ALIASES: usize = 16;
const MAX_REMOTE_SKILL_CONFLICTS: usize = 16;
const MAX_REMOTE_SKILL_AVAILABILITY: usize = 32;
const MAX_REMOTE_PLUGIN_ENTRIES: usize = 128;
const MAX_REMOTE_PLUGIN_CONNECTIONS: usize = 128;
const MAX_REMOTE_PLUGIN_PERMISSIONS: usize = 24;
const MAX_REMOTE_RUNTIME_MODELS: usize = 32;
const MAX_REMOTE_RUNTIME_EFFORTS: usize = 8;
const MAX_REMOTE_MODEL_ID_BYTES: usize = 96;
const MAX_REMOTE_MODEL_DISPLAY_BYTES: usize = 128;
const MAX_REMOTE_MODEL_DESCRIPTION_BYTES: usize = 512;
const MAX_REMOTE_EFFORT_ID_BYTES: usize = 32;
const MAX_REMOTE_EFFORT_DESCRIPTION_BYTES: usize = 256;
// Codex 0.155.1 includes bounded model-specific instruction templates in
// `codex debug models`. A normal five-model catalog is already ~350 KiB, so the
// old 256 KiB cap rejected the live catalog before we could strip it down to the
// small remote DTO. Keep the local command output bounded, but high enough for
// the current vendor payload; only the tiny allowlisted fields below leave the
// desktop process.
const MAX_CODEX_MODEL_CATALOG_BYTES: usize = 1024 * 1024;
const CODEX_MODEL_CATALOG_TIMEOUT: Duration = Duration::from_secs(6);
const CODEX_MODEL_UI_TIMEOUT: Duration = Duration::from_secs(3);
const CODEX_MODEL_UI_POLL: Duration = Duration::from_millis(25);

static CODEX_MODEL_SELECT: Mutex<()> = Mutex::new(());

#[derive(Debug, serde::Deserialize)]
struct CodexModelCatalog {
    models: Vec<CodexModelCatalogEntry>,
}

#[derive(Debug, serde::Deserialize)]
struct CodexModelCatalogEntry {
    slug: String,
    display_name: String,
    description: String,
    visibility: String,
    default_reasoning_level: String,
    supported_reasoning_levels: Vec<CodexReasoningLevel>,
}

#[derive(Debug, serde::Deserialize)]
struct CodexReasoningLevel {
    effort: String,
    description: String,
}

fn bounded_vendor_text(value: &str, max_bytes: usize) -> String {
    let sanitized: String = value
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    if sanitized.len() <= max_bytes {
        return sanitized;
    }
    let mut end = max_bytes.min(sanitized.len());
    while end > 0 && !sanitized.is_char_boundary(end) {
        end -= 1;
    }
    sanitized[..end].to_string()
}

fn valid_catalog_token(value: &str, max_bytes: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_bytes
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn parse_codex_model_catalog(json: &str) -> RemoteResult<Vec<RemoteRuntimeModel>> {
    if json.len() > MAX_CODEX_MODEL_CATALOG_BYTES {
        return Err(RemoteError::ProviderUnavailable);
    }
    let catalog: CodexModelCatalog =
        serde_json::from_str(json).map_err(|_| RemoteError::ProviderUnavailable)?;
    let mut models = Vec::new();
    for entry in catalog.models {
        if models.len() >= MAX_REMOTE_RUNTIME_MODELS {
            break;
        }
        if entry.visibility != "list"
            || !valid_catalog_token(&entry.slug, MAX_REMOTE_MODEL_ID_BYTES)
            || !valid_catalog_token(&entry.default_reasoning_level, MAX_REMOTE_EFFORT_ID_BYTES)
        {
            continue;
        }
        let mut efforts = Vec::new();
        for level in entry.supported_reasoning_levels {
            if efforts.len() >= MAX_REMOTE_RUNTIME_EFFORTS {
                break;
            }
            if !valid_catalog_token(&level.effort, MAX_REMOTE_EFFORT_ID_BYTES) {
                continue;
            }
            efforts.push(RemoteRuntimeModelEffort {
                effort: level.effort,
                description: bounded_vendor_text(
                    &level.description,
                    MAX_REMOTE_EFFORT_DESCRIPTION_BYTES,
                ),
            });
        }
        if efforts.is_empty()
            || !efforts
                .iter()
                .any(|effort| effort.effort == entry.default_reasoning_level)
        {
            continue;
        }
        models.push(RemoteRuntimeModel {
            id: entry.slug,
            display_name: bounded_vendor_text(&entry.display_name, MAX_REMOTE_MODEL_DISPLAY_BYTES),
            description: bounded_vendor_text(
                &entry.description,
                MAX_REMOTE_MODEL_DESCRIPTION_BYTES,
            ),
            default_reasoning_effort: entry.default_reasoning_level,
            supported_reasoning_efforts: efforts,
        });
    }
    if models.is_empty() {
        Err(RemoteError::ProviderUnavailable)
    } else {
        Ok(models)
    }
}

struct BoundedChildOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stdout_overflowed: bool,
    stderr_overflowed: bool,
}

fn drain_bounded<R: Read>(mut reader: R, max_bytes: usize) -> std::io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::with_capacity(max_bytes.min(64 * 1024));
    let mut overflowed = false;
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        let remaining = max_bytes.saturating_sub(kept.len());
        let take = remaining.min(read);
        kept.extend_from_slice(&buffer[..take]);
        if take < read {
            overflowed = true;
        }
        // Keep draining after the cap is reached. Stopping here would recreate
        // the pipe-fill deadlock this helper exists to prevent.
    }
    Ok((kept, overflowed))
}

fn collect_bounded_child_output(
    mut child: Child,
    timeout: Duration,
    max_stdout_bytes: usize,
    max_stderr_bytes: usize,
) -> RemoteResult<BoundedChildOutput> {
    let stdout = child
        .stdout
        .take()
        .ok_or(RemoteError::ProviderUnavailable)?;
    let stderr = child
        .stderr
        .take()
        .ok_or(RemoteError::ProviderUnavailable)?;
    let stdout_reader = std::thread::spawn(move || drain_bounded(stdout, max_stdout_bytes));
    let stderr_reader = std::thread::spawn(move || drain_bounded(stderr, max_stderr_bytes));

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(CODEX_MODEL_UI_POLL),
            Ok(None) | Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(RemoteError::ProviderUnavailable);
            }
        }
    };

    // `try_wait` has observed termination; joining the drainers is now bounded
    // by the pipe closing and does not depend on the child producing less than
    // an OS pipe buffer.
    let (stdout, stdout_overflowed) = stdout_reader
        .join()
        .map_err(|_| RemoteError::ProviderUnavailable)?
        .map_err(|_| RemoteError::ProviderUnavailable)?;
    let (_, stderr_overflowed) = stderr_reader
        .join()
        .map_err(|_| RemoteError::ProviderUnavailable)?
        .map_err(|_| RemoteError::ProviderUnavailable)?;

    Ok(BoundedChildOutput {
        status,
        stdout,
        stdout_overflowed,
        stderr_overflowed,
    })
}

fn codex_models_for_session(
    record: &session::RuntimeSessionRecord,
) -> RemoteResult<Vec<RemoteRuntimeModel>> {
    if record.runtime_id != crate::runtime::RUNTIME_CODEX_CLI
        || record.transport != session::SessionTransport::Pty
        || !record.status.is_live()
    {
        return Err(RemoteError::SessionUnavailable);
    }
    let arguments = vec!["debug".to_string(), "models".to_string()];
    let invocation = crate::process::invocation(Path::new(&record.executable_path), &arguments);
    let mut command = crate::process::command(&invocation.program);
    command
        .args(&invocation.args)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in session::sanitized_environment() {
        command.env(key, value);
    }
    if let Some((key, directory)) =
        crate::accounts::active_config_home(crate::runtime::RUNTIME_CODEX_CLI)
    {
        command.env(key, directory);
    }
    let child = command
        .spawn()
        .map_err(|_| RemoteError::ProviderUnavailable)?;
    let output = collect_bounded_child_output(
        child,
        CODEX_MODEL_CATALOG_TIMEOUT,
        MAX_CODEX_MODEL_CATALOG_BYTES,
        64 * 1024,
    )?;
    if !output.status.success() || output.stdout_overflowed || output.stderr_overflowed {
        return Err(RemoteError::ProviderUnavailable);
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| RemoteError::ProviderUnavailable)?;
    parse_codex_model_catalog(text)
}

fn current_codex_model(
    output: &str,
    models: &[RemoteRuntimeModel],
) -> (Option<String>, Option<String>) {
    let plain = crate::verify::strip_ansi(output);
    let mut latest: Option<(usize, String, String)> = None;
    for model in models {
        for effort in &model.supported_reasoning_efforts {
            let needle = format!("{} {}", model.id, effort.effort);
            if let Some(index) = plain.rfind(&needle) {
                if latest.as_ref().is_none_or(|(seen, _, _)| index > *seen) {
                    latest = Some((index, model.id.clone(), effort.effort.clone()));
                }
            }
        }
    }
    latest
        .map(|(_, model, effort)| (Some(model), Some(effort)))
        .unwrap_or((None, None))
}

fn fresh_replay(
    before: &session::RuntimeOutputReplay,
    after: &session::RuntimeOutputReplay,
) -> String {
    if after.next_sequence <= before.next_sequence {
        return String::new();
    }
    if after.data.starts_with(&before.data) {
        after.data[before.data.len()..].to_string()
    } else {
        after.data.clone()
    }
}

fn wait_for_codex_ui(
    sessions: &SessionManager,
    session_id: &str,
    before: &session::RuntimeOutputReplay,
    marker: &str,
) -> RemoteResult<String> {
    let deadline = Instant::now() + CODEX_MODEL_UI_TIMEOUT;
    while Instant::now() < deadline {
        let replay = sessions
            .output_replay(session_id)
            .ok_or(RemoteError::SessionUnavailable)?;
        let plain = crate::verify::strip_ansi(&fresh_replay(before, &replay));
        if plain.contains(marker) {
            return Ok(plain);
        }
        std::thread::sleep(CODEX_MODEL_UI_POLL);
    }
    Err(RemoteError::SessionUnavailable)
}

fn wait_for_codex_model_state(
    sessions: &SessionManager,
    session_id: &str,
    models: &[RemoteRuntimeModel],
    model_id: &str,
    effort: &str,
) -> RemoteResult<()> {
    let deadline = Instant::now() + CODEX_MODEL_UI_TIMEOUT;
    while Instant::now() < deadline {
        let replay = sessions
            .output_replay(session_id)
            .ok_or(RemoteError::SessionUnavailable)?;
        let (current_model, current_effort) = current_codex_model(&replay.data, models);
        if current_model.as_deref() == Some(model_id) && current_effort.as_deref() == Some(effort) {
            return Ok(());
        }
        std::thread::sleep(CODEX_MODEL_UI_POLL);
    }
    Err(RemoteError::SessionUnavailable)
}

fn picker_current_model(picker: &str, models: &[RemoteRuntimeModel]) -> Option<usize> {
    models
        .iter()
        .position(|model| picker.contains(&format!("{} (current)", model.id)))
}

fn picker_highlighted_index(picker: &str) -> Option<usize> {
    picker.lines().rev().find_map(|line| {
        let highlighted = line.trim_start().strip_prefix('›')?.trim_start();
        let number = highlighted
            .split_once('.')?
            .0
            .trim()
            .parse::<usize>()
            .ok()?;
        number.checked_sub(1)
    })
}

fn target_reasoning_effort(
    model: &RemoteRuntimeModel,
    current_effort: Option<&str>,
    requested_effort: Option<&str>,
) -> RemoteResult<String> {
    if let Some(requested) = requested_effort {
        if !valid_catalog_token(requested, MAX_REMOTE_EFFORT_ID_BYTES)
            || !model
                .supported_reasoning_efforts
                .iter()
                .any(|effort| effort.effort == requested)
        {
            return Err(RemoteError::InvalidRequest);
        }
        return Ok(requested.to_string());
    }
    if let Some(current) = current_effort {
        if model
            .supported_reasoning_efforts
            .iter()
            .any(|effort| effort.effort == current)
        {
            return Ok(current.to_string());
        }
    }
    Ok(model.default_reasoning_effort.clone())
}

fn reasoning_picker_route(target_effort_index: usize) -> (usize, Option<usize>) {
    if target_effort_index < 4 {
        (target_effort_index, None)
    } else {
        (4, Some(target_effort_index - 4))
    }
}

fn write_fixed_codex_key(
    sessions: &SessionManager,
    session_id: &str,
    bytes: &[u8],
) -> RemoteResult<()> {
    sessions
        .write_input(session_id, bytes)
        .map_err(|_| RemoteError::SessionUnavailable)
}

fn close_codex_picker_best_effort(sessions: &SessionManager, session_id: &str) {
    // A failed picker transaction must not strand the Desktop CLI inside an
    // invisible menu while the phone continues to present a chat composer.
    // Escape is fixed control input; user/model text is never forwarded here.
    for _ in 0..3 {
        let _ = sessions.write_input(session_id, b"\x1b");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn move_codex_picker(
    sessions: &SessionManager,
    session_id: &str,
    current_index: usize,
    target_index: usize,
) -> RemoteResult<()> {
    let (key, count): (&[u8], usize) = if target_index >= current_index {
        (b"\x1b[B", target_index - current_index)
    } else {
        (b"\x1b[A", current_index - target_index)
    };
    for _ in 0..count {
        write_fixed_codex_key(sessions, session_id, key)?;
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn select_codex_model_in_pty(
    sessions: &SessionManager,
    session_id: &str,
    models: &[RemoteRuntimeModel],
    target_index: usize,
    target_effort: &str,
) -> RemoteResult<()> {
    let _guard = CODEX_MODEL_SELECT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let result = (|| -> RemoteResult<()> {
        let target = models
            .get(target_index)
            .ok_or(RemoteError::InvalidRequest)?;
        let before = sessions
            .output_replay(session_id)
            .ok_or(RemoteError::SessionUnavailable)?;

        // Fixed local slash command. The requested model id is used only to choose
        // a validated row below; it is never typed into the terminal.
        write_fixed_codex_key(sessions, session_id, b"\x1b[200~/model\x1b[201~")?;
        std::thread::sleep(Duration::from_millis(700));
        write_fixed_codex_key(sessions, session_id, b"\r")?;
        let picker = wait_for_codex_ui(sessions, session_id, &before, "Select Model and Effort")?;
        let current_index =
            picker_current_model(&picker, models).ok_or(RemoteError::SessionUnavailable)?;

        move_codex_picker(sessions, session_id, current_index, target_index)?;

        let before_reasoning = sessions
            .output_replay(session_id)
            .ok_or(RemoteError::SessionUnavailable)?;
        write_fixed_codex_key(sessions, session_id, b"\r")?;
        let reasoning_picker = wait_for_codex_ui(
            sessions,
            session_id,
            &before_reasoning,
            &format!("Select Reasoning Level for {}", target.id),
        )?;

        let target_effort_index = target
            .supported_reasoning_efforts
            .iter()
            .position(|effort| effort.effort == target_effort)
            .ok_or(RemoteError::InvalidRequest)?;
        let reasoning_current_index =
            picker_highlighted_index(&reasoning_picker).ok_or(RemoteError::SessionUnavailable)?;

        // Codex 0.155.1 shows the first four live catalog efforts directly. Later
        // efforts are selected through the fixed fifth "More reasoning…" row.
        let (reasoning_target_index, advanced_target_index) =
            reasoning_picker_route(target_effort_index);
        if let Some(advanced_target_index) = advanced_target_index {
            move_codex_picker(
                sessions,
                session_id,
                reasoning_current_index,
                reasoning_target_index,
            )?;
            let before_advanced = sessions
                .output_replay(session_id)
                .ok_or(RemoteError::SessionUnavailable)?;
            write_fixed_codex_key(sessions, session_id, b"\r")?;
            let advanced_picker =
                wait_for_codex_ui(sessions, session_id, &before_advanced, "Advanced Reasoning")?;
            let advanced_current_index = picker_highlighted_index(&advanced_picker)
                .ok_or(RemoteError::SessionUnavailable)?;
            move_codex_picker(
                sessions,
                session_id,
                advanced_current_index,
                advanced_target_index,
            )?;
            write_fixed_codex_key(sessions, session_id, b"\r")?;
        } else {
            move_codex_picker(
                sessions,
                session_id,
                reasoning_current_index,
                reasoning_target_index,
            )?;
            write_fixed_codex_key(sessions, session_id, b"\r")?;
        }
        wait_for_codex_model_state(sessions, session_id, models, &target.id, target_effort)?;
        Ok(())
    })();

    if result.is_err() {
        close_codex_picker_best_effort(sessions, session_id);
    }
    result
}

fn runtime_models_state(
    sessions: &SessionManager,
    session_id: &str,
    models: Vec<RemoteRuntimeModel>,
) -> RemoteResult<RemoteRuntimeModelsState> {
    let replay = sessions
        .output_replay(session_id)
        .ok_or(RemoteError::SessionUnavailable)?;
    let (current_model_id, current_effort) = current_codex_model(&replay.data, &models);
    Ok(RemoteRuntimeModelsState {
        session_id: session_id.to_string(),
        current_model_id,
        current_effort,
        models,
    })
}

fn tail_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let overflow = value.len() - max_bytes;
    let cut = value
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= overflow)
        .unwrap_or(value.len());
    value[cut..].to_string()
}

pub(crate) fn workspace_write_lock() -> MutexGuard<'static, ()> {
    WORKSPACE_WRITE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone)]
pub(crate) struct WorkspaceStore {
    root: PathBuf,
}

impl WorkspaceStore {
    pub(crate) fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    fn workspace_file(&self) -> PathBuf {
        self.root.join("workspace.json")
    }

    fn load_unlocked(&self) -> RemoteResult<records::Workspace> {
        let task_state = self.root.join("task-state.json");
        let recent_projects = self.root.join("recent-projects.json");
        let mut workspace = records::load(
            &self.workspace_file(),
            records::LegacyFiles {
                task_state: &task_state,
                recent_projects: &recent_projects,
            },
        );
        if workspace.read_only {
            Err(RemoteError::Internal)
        } else {
            if crate::workspaces::migrate_saved_configurations(&mut workspace) {
                workspace.migrated = true;
            }
            records::persist_migration(&self.workspace_file(), &mut workspace)
                .map_err(|_| RemoteError::Internal)?;
            Ok(workspace)
        }
    }

    fn load(&self) -> RemoteResult<records::Workspace> {
        let _lock = workspace_write_lock();
        self.load_unlocked()
    }

    fn update<T>(
        &self,
        action: impl FnOnce(&mut records::Workspace) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        let _lock = workspace_write_lock();
        let mut workspace = self.load_unlocked()?;
        let result = action(&mut workspace)?;
        records::save(&self.workspace_file(), &workspace).map_err(|_| RemoteError::Internal)?;
        Ok(result)
    }

    #[cfg(test)]
    fn save_for_test(&self, workspace: &records::Workspace) {
        records::save(&self.workspace_file(), workspace).expect("workspace save");
    }
}

/// Backend object future HTTP/WebSocket adapters can own without knowing about
/// Tauri. Runtime session ids, AgentRun ids, and conversation ids remain typed
/// separately through [`SessionTarget`].
pub struct RemoteApi {
    store: WorkspaceStore,
    sessions: Arc<SessionManager>,
    events: Arc<EventHub>,
}

impl RemoteApi {
    pub fn new(
        app_data_dir: PathBuf,
        sessions: Arc<SessionManager>,
        events: Arc<EventHub>,
    ) -> Self {
        Self {
            store: WorkspaceStore::new(app_data_dir),
            sessions,
            events,
        }
    }

    pub fn event_hub(&self) -> Arc<EventHub> {
        self.events.clone()
    }

    fn project_root(&self, project_id: &str) -> RemoteResult<PathBuf> {
        let workspace = self.store.load()?;
        let project = workspace
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .ok_or(RemoteError::ProjectNotFound)?;
        files::root_of(Path::new(&project.canonical_path)).map_err(|_| RemoteError::ProjectNotFound)
    }

    fn resolve_project_working_directory(
        &self,
        project_id: &str,
        relative: &str,
    ) -> RemoteResult<(PathBuf, Option<String>)> {
        let root = self.project_root(project_id)?;
        let resolved = files::resolve(&root, relative).map_err(|_| RemoteError::NotFound)?;
        if !resolved.is_dir() {
            return Err(RemoteError::NotFound);
        }
        let absolute = resolved.to_string_lossy().into_owned();
        Ok((resolved, safe_relative_working_dir(&root, Some(&absolute))))
    }

    pub(crate) fn project_path_for_remote(&self, project_id: &str) -> RemoteResult<String> {
        let workspace = self.store.load()?;
        workspace
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| project.canonical_path.clone())
            .ok_or(RemoteError::ProjectNotFound)
    }

    pub async fn list_project_files(
        &self,
        project_id: &str,
        path: &str,
    ) -> RemoteResult<files::DirectoryListing> {
        let root = self.project_root(project_id)?;
        files::list_directory(&root, path).map_err(|_| RemoteError::NotFound)
    }

    pub async fn read_project_file(
        &self,
        project_id: &str,
        path: &str,
    ) -> RemoteResult<files::FileContent> {
        let root = self.project_root(project_id)?;
        let content = files::read_file(&root, path).map_err(|_| RemoteError::NotFound)?;
        if content.text.len() > MAX_REMOTE_PAYLOAD_TEXT_BYTES {
            return Err(RemoteError::MessageTooLarge);
        }
        Ok(content)
    }

    pub async fn write_project_file(
        &self,
        project_id: &str,
        path: &str,
        text: &str,
        expected_modified_at: Option<u64>,
        expected_revision: Option<&str>,
    ) -> RemoteResult<files::FileContent> {
        if text.len() > crate::session::MAX_MESSAGE_BYTES {
            return Err(RemoteError::MessageTooLarge);
        }
        let root = self.project_root(project_id)?;
        files::write_file_revision(&root, path, text, expected_modified_at, expected_revision)
            .map_err(|error| {
                if error.contains("changed on disk") {
                    RemoteError::Conflict
                } else {
                    RemoteError::NotFound
                }
            })
    }

    pub async fn list_projects(&self) -> RemoteResult<Vec<ProjectSummary>> {
        let mut projects: Vec<_> = self
            .store
            .load()?
            .projects
            .iter()
            .map(ProjectSummary::from)
            .collect();
        projects.sort_by_key(|project| std::cmp::Reverse(project.last_opened_at));
        Ok(projects)
    }

    /// Lists the saved terminal grids that the desktop sidebar calls
    /// workspaces. Absolute project and pane paths never cross this boundary;
    /// only a relative folder label is returned.
    pub async fn list_workspaces(&self) -> RemoteResult<Vec<RemoteWorkspaceSummary>> {
        let workspace = self.store.load()?;
        let sessions = self.sessions.list_sessions();
        let mut configurations: Vec<_> = workspace
            .workspace_configurations
            .iter()
            .map(|configuration| {
                let project = workspace
                    .projects
                    .iter()
                    .find(|project| project.id == configuration.project_id);
                let project_root = project.map(|project| Path::new(&project.canonical_path));
                let terminals = configuration
                    .terminals
                    .iter()
                    .map(|terminal| {
                        let live_session = sessions
                            .iter()
                            .find(|session| {
                                session.status.is_live()
                                    && session.terminal_configuration_id.as_deref()
                                        == Some(terminal.id.as_str())
                            })
                            .map(runtime_session_summary);
                        RemoteWorkspaceTerminal {
                            id: terminal.id.clone(),
                            pane_id: terminal.pane_id.clone(),
                            position: terminal.position,
                            runtime_id: terminal.runtime_id.clone(),
                            role: terminal.role.clone(),
                            display_name: terminal.display_name.clone(),
                            working_dir: project_root.and_then(|root| {
                                safe_relative_working_dir(root, terminal.working_dir.as_deref())
                            }),
                            live_session,
                        }
                    })
                    .collect();
                RemoteWorkspaceSummary {
                    id: configuration.id.clone(),
                    project_id: configuration.project_id.clone(),
                    project_name: project
                        .map(|project| project.name.clone())
                        .unwrap_or_else(|| "Project unavailable".to_string()),
                    name: configuration.name.clone(),
                    created_at: configuration.created_at,
                    updated_at: configuration.updated_at,
                    last_opened_at: configuration.last_opened_at,
                    product_mode: match configuration.product_mode {
                        crate::workspaces::ProductMode::ProofSpace => "proofspace",
                        crate::workspaces::ProductMode::ProofSwarm => "proofswarm",
                    }
                    .to_string(),
                    layout: RemoteWorkspaceLayout {
                        preset_id: configuration.layout.preset_id.clone(),
                        rows: configuration.layout.rows,
                        columns: configuration.layout.columns,
                        terminal_count: configuration.layout.terminal_count,
                        custom: configuration.layout.custom,
                        pane_sizes: configuration.layout.pane_sizes.clone(),
                    },
                    terminals,
                }
            })
            .collect();
        configurations.sort_by_key(|configuration| std::cmp::Reverse(configuration.last_opened_at));
        Ok(configurations)
    }

    /// Returns the mobile-safe ProofSwarm dashboards for saved Swarm
    /// workspaces. The renderer's dashboard is intentionally not reused here:
    /// it contains absolute board/worktree paths and full proof-package data.
    pub async fn list_swarm_dashboards(&self) -> RemoteResult<Vec<RemoteSwarmDashboard>> {
        let workspace = self.store.load()?;
        let mut dashboards = workspace
            .workspace_configurations
            .iter()
            .filter(|configuration| {
                matches!(
                    configuration.product_mode,
                    crate::workspaces::ProductMode::ProofSwarm
                )
            })
            .map(|configuration| swarm_dashboard_dto(&workspace, &self.sessions, configuration))
            .collect::<RemoteResult<Vec<_>>>()?;
        dashboards.sort_by(|left, right| {
            right
                .run
                .as_ref()
                .map(|run| run.updated_at)
                .unwrap_or(0)
                .cmp(&left.run.as_ref().map(|run| run.updated_at).unwrap_or(0))
        });
        Ok(dashboards)
    }

    /// Returns ProofCheck workspaces without exposing the canonical project
    /// directory, raw command output, or per-finding evidence attachments.
    pub async fn list_proofcheck_workspaces(&self) -> RemoteResult<Vec<RemoteProofCheckWorkspace>> {
        let workspace = self.store.load()?;
        Ok(workspace
            .proofcheck_workspaces
            .iter()
            .map(|proofcheck| proofcheck_workspace_dto(&workspace, proofcheck))
            .collect())
    }

    pub async fn list_project_sessions(
        &self,
        project_id: &str,
    ) -> RemoteResult<ProjectSessionList> {
        let workspace = self.store.load()?;
        if !workspace
            .projects
            .iter()
            .any(|project| project.id == project_id)
        {
            return Err(RemoteError::ProjectNotFound);
        }

        let mut runtime_sessions: Vec<_> = self
            .sessions
            .list_sessions()
            .into_iter()
            .filter(|session| session.project_id == project_id)
            .map(|session| runtime_session_summary(&session))
            .collect();
        runtime_sessions.sort_by_key(|session| std::cmp::Reverse(session.started_at));

        let mut agent_runs: Vec<_> = workspace
            .agent_runs
            .iter()
            .filter(|run| run.project_id == project_id)
            .map(agent_run_summary)
            .collect();
        agent_runs.sort_by_key(|run| std::cmp::Reverse(run.started_at));

        let mut conversations: Vec<_> = workspace
            .agent_conversations
            .iter()
            .filter(|conversation| conversation.project_id.as_deref() == Some(project_id))
            .map(|conversation| conversation_dto(&workspace, conversation))
            .collect();
        conversations.sort_by_key(|conversation| std::cmp::Reverse(conversation.updated_at));

        Ok(ProjectSessionList {
            project_id: project_id.to_string(),
            runtime_sessions,
            agent_runs,
            conversations,
        })
    }

    pub async fn get_project_git_status(&self, project_id: &str) -> RemoteResult<RemoteGitStatus> {
        let root = self.project_root(project_id)?;
        let mut status = RemoteGitStatus::from(crate::git::inspect(
            &root,
            &crate::limits::ContextLimits::default(),
        ));
        status.recent_commits = crate::git::recent_commits(&root, 10)
            .unwrap_or_default()
            .into_iter()
            .map(|commit| RemoteGitCommit {
                short_id: commit.short_id,
                summary: commit.summary,
                committed_at: commit.committed_at,
            })
            .collect();
        Ok(status)
    }

    /// Runs one bounded git command in the project and returns its combined
    /// output. The argument list is fixed by the caller (never user-assembled),
    /// so a remote client can only reach the handful of actions below.
    /// `Ok(output)` when git exited 0, `Err(output)` when it did not; git's
    /// own words either way, bounded. `Err(RemoteError)` only when git could
    /// not be run at all.
    fn run_git(root: &std::path::Path, args: &[&str]) -> RemoteResult<Result<String, String>> {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            // Never block on a prompt: a remote client cannot answer one.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")
            .output()
            .map_err(|_| RemoteError::SessionUnavailable)?;
        let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.trim().is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(stderr.trim_end());
        }
        let bounded: String = text.chars().take(4_000).collect();
        Ok(if output.status.success() {
            Ok(bounded)
        } else {
            Err(bounded)
        })
    }

    /// Runs the steps in order; the first git failure ends the action with
    /// `ok: false` and git's message, so the phone can show *why*.
    fn git_action(
        root: &std::path::Path,
        action: &str,
        steps: &[&[&str]],
    ) -> RemoteResult<RemoteGitActionResult> {
        let mut log = String::new();
        for step in steps {
            match Self::run_git(root, step)? {
                Ok(output) => {
                    if !output.trim().is_empty() {
                        log.push_str(output.trim_end());
                        log.push('\n');
                    }
                }
                Err(output) => {
                    log.push_str(output.trim_end());
                    return Ok(RemoteGitActionResult {
                        ok: false,
                        action: action.into(),
                        output: log.chars().take(4_000).collect(),
                    });
                }
            }
        }
        Ok(RemoteGitActionResult {
            ok: true,
            action: action.into(),
            output: log.trim_end().chars().take(4_000).collect(),
        })
    }

    /// Stages everything (optionally) and commits with the given message.
    pub async fn git_commit(
        &self,
        project_id: &str,
        message: &str,
        stage_all: bool,
    ) -> RemoteResult<RemoteGitActionResult> {
        let message = message.trim();
        if message.is_empty() || message.chars().count() > 2_000 || message.starts_with('-') {
            return Err(RemoteError::InvalidRequest);
        }
        let root = self.project_root(project_id)?;
        let message = message.to_string();
        // Git can take seconds (hooks, large trees); keep it off the runtime.
        tokio::task::spawn_blocking(move || {
            if stage_all {
                Self::git_action(
                    &root,
                    "commit",
                    &[&["add", "-A"], &["commit", "-m", &message]],
                )
            } else {
                Self::git_action(&root, "commit", &[&["commit", "-m", &message]])
            }
        })
        .await
        .map_err(|_| RemoteError::Internal)?
    }

    /// Pushes the current branch to its upstream, setting one on `origin` if
    /// the branch has none yet. Never force-pushes.
    pub async fn git_push(&self, project_id: &str) -> RemoteResult<RemoteGitActionResult> {
        let root = self.project_root(project_id)?;
        // A push can wait on the network for a long time; never on the runtime.
        tokio::task::spawn_blocking(move || {
            let branch = match Self::run_git(&root, &["rev-parse", "--abbrev-ref", "HEAD"])? {
                Ok(value) => value.trim().to_string(),
                Err(_) => return Err(RemoteError::NotFound),
            };
            if branch.is_empty() || branch == "HEAD" {
                return Ok(RemoteGitActionResult {
                    ok: false,
                    action: "push".into(),
                    output: "HEAD is detached; check out a branch before pushing.".into(),
                });
            }
            let has_upstream = matches!(
                Self::run_git(&root, &["rev-parse", "--abbrev-ref", "@{upstream}"])?,
                Ok(_)
            );
            if has_upstream {
                Self::git_action(&root, "push", &[&["push"]])
            } else {
                Self::git_action(
                    &root,
                    "push",
                    &[&["push", "--set-upstream", "origin", &branch]],
                )
            }
        })
        .await
        .map_err(|_| RemoteError::Internal)?
    }

    /// Switches branches, creating the branch first when asked. Refuses names
    /// git itself would refuse, and never discards local changes (`git switch`
    /// aborts on conflict, which comes back as `conflict`).
    pub async fn git_checkout(
        &self,
        project_id: &str,
        branch: &str,
        create: bool,
    ) -> RemoteResult<RemoteGitActionResult> {
        let branch = branch.trim();
        let valid = !branch.is_empty()
            && branch.len() <= 200
            && !branch.starts_with('-')
            && branch
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/_-.".contains(c))
            && !branch.contains("..")
            && !branch.ends_with('/')
            && !branch.ends_with(".lock");
        if !valid {
            return Err(RemoteError::InvalidRequest);
        }
        let root = self.project_root(project_id)?;
        let branch = branch.to_string();
        tokio::task::spawn_blocking(move || {
            if create {
                Self::git_action(&root, "branch", &[&["switch", "-c", &branch]])
            } else {
                Self::git_action(&root, "checkout", &[&["switch", &branch]])
            }
        })
        .await
        .map_err(|_| RemoteError::Internal)?
    }

    pub async fn get_project_git_diff(&self, project_id: &str) -> RemoteResult<RemoteGitDiff> {
        let root = self.project_root(project_id)?;
        crate::git::diff(&root)
            .map(RemoteGitDiff::from)
            .map_err(|_| RemoteError::NotFound)
    }

    pub async fn search_project_files(
        &self,
        project_id: &str,
        query: &str,
        limit: Option<usize>,
    ) -> RemoteResult<Vec<String>> {
        if query.chars().count() > 200 {
            return Err(RemoteError::InvalidRequest);
        }
        let root = self.project_root(project_id)?;
        files::search_paths(&root, query, limit.unwrap_or(50).clamp(1, 50))
            .map_err(|_| RemoteError::NotFound)
    }

    pub async fn list_provider_statuses(&self) -> RemoteResult<Vec<RemoteProviderStatus>> {
        let view = crate::plugins::view();
        let mut statuses = view
            .entries
            .into_iter()
            .map(|entry| {
                let status = view
                    .connections
                    .iter()
                    .find(|connection| connection.plugin_id == entry.id)
                    .map(|connection| match connection.status {
                        crate::plugins::ConnectionStatus::Connected => "connected",
                        crate::plugins::ConnectionStatus::Expired => "expired",
                        crate::plugins::ConnectionStatus::ReauthorizationRequired => {
                            "reauthorizationRequired"
                        }
                        crate::plugins::ConnectionStatus::Error => "error",
                    })
                    .unwrap_or("notConnected")
                    .to_string();
                RemoteProviderStatus {
                    id: entry.id,
                    display_name: entry.display_name,
                    status,
                }
            })
            .collect::<Vec<_>>();
        statuses.sort_by(|left, right| {
            left.display_name
                .cmp(&right.display_name)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(statuses)
    }

    pub async fn list_agents(&self) -> RemoteResult<Vec<super::types::RemoteAgentProfile>> {
        let workspace = self.store.load()?;
        let plugins = crate::plugins::view();
        let mut history_budget = 100usize;
        let mut plugin_budget = 128usize;
        Ok(workspace
            .agent_profiles
            .iter()
            .filter(|profile| {
                agent_chat::validate_agent_profiles(std::slice::from_ref(*profile)).is_ok()
            })
            .take(128)
            .map(|profile| {
                let mut conversations: Vec<_> = workspace
                    .agent_conversations
                    .iter()
                    .filter(|conversation| {
                        conversation.agent_id.as_deref() == Some(profile.id.as_str())
                    })
                    .collect();
                conversations.sort_by(|left, right| {
                    right
                        .updated_at
                        .cmp(&left.updated_at)
                        .then_with(|| left.id.cmp(&right.id))
                });
                let history_count = conversations.len().min(history_budget).min(100);
                history_budget -= history_count;
                let safe_plugins: Vec<_> = plugins
                    .entries
                    .iter()
                    .filter(|entry| {
                        plugins
                            .enabled_agents
                            .get(&entry.id)
                            .is_some_and(|agents| agents.contains(&profile.provider_id))
                    })
                    .filter_map(|entry| {
                        plugins
                            .connections
                            .iter()
                            .find(|connection| connection.plugin_id == entry.id)
                            .map(|connection| RemoteProviderStatus {
                                id: bounded_text(&entry.id, 200),
                                display_name: remote_text(&entry.display_name, 240),
                                status: enum_string(connection.status),
                            })
                    })
                    .take(plugin_budget.min(64))
                    .collect();
                plugin_budget -= safe_plugins.len();
                super::types::RemoteAgentProfile {
                    id: bounded_text(&profile.id, 128),
                    name: remote_text(&profile.name, 320),
                    persona_id: profile
                        .persona_id
                        .as_deref()
                        .map(|id| bounded_text(id, 128)),
                    provider: provider_info(
                        &profile.provider_id,
                        profile.model_id.as_deref(),
                        profile.effort.as_deref(),
                    ),
                    provider_status: agent_provider_status(&profile.provider_id),
                    model_id: profile.model_id.as_deref().map(|id| bounded_text(id, 200)),
                    effort: profile
                        .effort
                        .as_deref()
                        .map(|effort| bounded_text(effort, 32)),
                    computer_use: profile.computer_use,
                    created_at: profile.created_at,
                    updated_at: profile.updated_at,
                    conversations: conversations
                        .into_iter()
                        .take(history_count)
                        .map(|conversation| {
                            let title = conversation
                                .title
                                .as_deref()
                                .map(|title| remote_text(title, 80))
                                .unwrap_or_else(|| {
                                    workspace
                                        .agent_conversation_messages
                                        .iter()
                                        .find(|message| {
                                            message.conversation_id == conversation.id
                                                && message.role
                                                    == records::AgentConversationMessageRole::User
                                        })
                                        .map(|message| remote_text(&message.content, 80))
                                        .unwrap_or_else(|| "New conversation".into())
                                });
                            super::types::RemoteAgentConversationSummary {
                                id: bounded_text(&conversation.id, 160),
                                title,
                                status: enum_name(conversation.status),
                                created_at: conversation.created_at,
                                updated_at: conversation.updated_at,
                                project_id: conversation.project_id.clone(),
                                agent_id: conversation.agent_id.clone(),
                                provider: provider_info(
                                    &conversation.provider_id,
                                    conversation.model_id.as_deref(),
                                    conversation.effort.as_deref(),
                                ),
                                working_directory: conversation.working_directory.clone(),
                            }
                        })
                        .collect(),
                    plugins: safe_plugins,
                }
            })
            .collect())
    }

    pub async fn start_agent_conversation(
        &self,
        agent_id: &str,
        message: &str,
    ) -> RemoteResult<Conversation> {
        if message.trim().is_empty() || message.len() > 64 * 1024 {
            return Err(RemoteError::InvalidRequest);
        }
        let workspace = self.store.load()?;
        let profile = workspace
            .agent_profiles
            .iter()
            .find(|profile| profile.id == agent_id)
            .cloned()
            .ok_or(RemoteError::NotFound)?;
        agent_chat::validate_agent_profiles(std::slice::from_ref(&profile))
            .map_err(|_| RemoteError::InvalidRequest)?;
        if !matches!(
            agent_provider_status(&profile.provider_id).as_str(),
            "ready" | "unverified"
        ) {
            return Err(RemoteError::SessionUnavailable);
        }
        if profile.provider_id == crate::agents::AGENT_CLAUDE_CODE {
            return self
                .start_claude_agent_conversation(profile, Some(agent_id), None, None, None, message)
                .await;
        }
        let chat_key = format!("mobile_{}", uuid::Uuid::new_v4().simple());
        let conversation_id = agent_conversation_id(&chat_key);
        let prompt = profile
            .brief
            .as_deref()
            .filter(|brief| !brief.trim().is_empty())
            .map(|brief| {
                format!(
                    "Standing instructions for this agent:\n{brief}\n\nUser request:\n{message}"
                )
            })
            .unwrap_or_else(|| message.to_string());
        let request = agent_chat::AgentChatTurnRequest {
            chat_key,
            project_id: None,
            working_directory: None,
            working_directory_label: None,
            agent_id: Some(profile.id.clone()),
            provider_id: profile.provider_id.clone(),
            model: profile.model_id.clone(),
            effort: profile.effort.clone(),
            session_id: None,
            message: prompt,
            display_text: message.to_string(),
            skill_metadata: None,
            from_remote: true,
            computer_use: profile.computer_use,
        };
        agent_chat::start_turn(
            self.store.root().to_path_buf(),
            self.store.clone(),
            request,
            self.events.clone(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
        )
        .map_err(|error| map_agent_start_error(&error))?;
        self.get_session_history(SessionTarget::AgentConversation(conversation_id))
            .await
    }

    /// Starts a Code-tab conversation in a registered project folder. The
    /// remote client never supplies an absolute path; the Desktop resolves the
    /// project-relative folder and keeps the provider process here.
    pub async fn start_code_conversation(
        &self,
        agent_id: Option<&str>,
        provider_id: Option<&str>,
        model_id: Option<&str>,
        effort: Option<&str>,
        project_id: &str,
        working_directory: &str,
        message: &str,
    ) -> RemoteResult<Conversation> {
        if message.len() > 64 * 1024 || project_id.trim().is_empty() {
            return Err(RemoteError::InvalidRequest);
        }

        let workspace = self.store.load()?;
        let profile = agent_id
            .filter(|id| !id.trim().is_empty())
            .map(|id| {
                workspace
                    .agent_profiles
                    .iter()
                    .find(|profile| profile.id == id)
                    .cloned()
                    .ok_or(RemoteError::NotFound)
            })
            .transpose()?;
        if let Some(profile) = profile.as_ref() {
            agent_chat::validate_agent_profiles(std::slice::from_ref(profile))
                .map_err(|_| RemoteError::InvalidRequest)?;
        }

        let selected_provider = provider_id
            .filter(|id| !id.trim().is_empty())
            .or_else(|| profile.as_ref().map(|profile| profile.provider_id.as_str()))
            .ok_or(RemoteError::InvalidRequest)?
            .to_string();
        if profile
            .as_ref()
            .is_some_and(|profile| profile.provider_id != selected_provider)
        {
            return Err(RemoteError::InvalidRequest);
        }
        if !matches!(
            agent_provider_status(&selected_provider).as_str(),
            "ready" | "unverified"
        ) {
            return Err(RemoteError::SessionUnavailable);
        }

        let (directory, directory_label) =
            self.resolve_project_working_directory(project_id, working_directory)?;
        let model = model_id
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                profile
                    .as_ref()
                    .and_then(|profile| profile.model_id.as_deref())
            })
            .map(str::to_string);
        let selected_effort = effort
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                profile
                    .as_ref()
                    .and_then(|profile| profile.effort.as_deref())
            })
            .map(str::to_string);
        let chat_key = format!("code_{}", uuid::Uuid::new_v4().simple());

        // A Code tab chat is a durable thread, not a one-shot prompt. Create
        // the thread immediately and defer provider launch until the user
        // sends an actual message. This keeps opening a new chat fast and
        // makes an empty first turn a valid, intentional state.
        if message.trim().is_empty() {
            self.create_idle_code_conversation(
                &chat_key,
                agent_id,
                &selected_provider,
                model.as_deref(),
                selected_effort.as_deref(),
                project_id,
                directory_label.as_deref(),
            )?;
            return self
                .get_session_history(SessionTarget::AgentConversation(agent_conversation_id(
                    &chat_key,
                )))
                .await;
        }

        if selected_provider == crate::agents::AGENT_CLAUDE_CODE {
            let profile = profile.unwrap_or_else(|| records::AgentProfileRecord {
                id: String::new(),
                name: "Claude Code".into(),
                persona_id: None,
                provider_id: selected_provider.clone(),
                model_id: model.clone(),
                effort: selected_effort.clone(),
                brief: None,
                computer_use: false,
                created_at: 0,
                updated_at: 0,
            });
            return self
                .start_claude_agent_conversation(
                    profile,
                    agent_id,
                    Some(project_id),
                    Some(&directory),
                    directory_label.as_deref(),
                    message,
                )
                .await;
        }

        if !matches!(
            selected_provider.as_str(),
            crate::agents::AGENT_CODEX_CLI | crate::agents::AGENT_OPENCODE
        ) {
            return self
                .start_interactive_code_conversation(
                    agent_id,
                    &selected_provider,
                    project_id,
                    directory,
                    directory_label,
                    message,
                    profile.as_ref().is_some_and(|profile| profile.computer_use),
                )
                .await;
        }

        let prompt = profile
            .as_ref()
            .and_then(|profile| profile.brief.as_deref())
            .filter(|brief| !brief.trim().is_empty())
            .map(|brief| {
                format!(
                    "Standing instructions for this agent:\n{brief}\n\nUser request:\n{message}"
                )
            })
            .unwrap_or_else(|| message.to_string());
        let conversation_id = agent_conversation_id(&chat_key);
        let request = agent_chat::AgentChatTurnRequest {
            chat_key,
            project_id: Some(project_id.to_string()),
            working_directory: Some(directory),
            working_directory_label: directory_label,
            agent_id: agent_id.map(str::to_string),
            provider_id: selected_provider,
            model,
            effort: selected_effort,
            session_id: None,
            message: prompt,
            display_text: message.to_string(),
            skill_metadata: None,
            from_remote: true,
            computer_use: profile.as_ref().is_some_and(|profile| profile.computer_use),
        };
        agent_chat::start_turn(
            self.store.root().to_path_buf(),
            self.store.clone(),
            request,
            self.events.clone(),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
        )
        .map_err(|error| map_agent_start_error(&error))?;
        self.get_session_history(SessionTarget::AgentConversation(conversation_id))
            .await
    }

    fn create_idle_code_conversation(
        &self,
        chat_key: &str,
        agent_id: Option<&str>,
        provider_id: &str,
        model_id: Option<&str>,
        effort: Option<&str>,
        project_id: &str,
        working_directory: Option<&str>,
    ) -> RemoteResult<()> {
        let conversation_id = agent_conversation_id(chat_key);
        self.store
            .update(|workspace| {
                let now = now_millis();
                workspace
                    .agent_conversations
                    .push(records::AgentConversationRecord {
                        id: conversation_id,
                        frontend_chat_key: chat_key.to_string(),
                        title: Some("New coding thread".to_string()),
                        project_id: Some(project_id.to_string()),
                        working_directory: working_directory.map(str::to_string),
                        agent_id: agent_id.map(str::to_string),
                        provider_id: provider_id.to_string(),
                        model_id: model_id.map(str::to_string),
                        effort: effort.map(str::to_string),
                        provider_session_id: None,
                        status: records::AgentConversationStatus::Idle,
                        last_error: None,
                        created_at: now,
                        updated_at: now,
                    });
                Ok(())
            })
            .map_err(|_| RemoteError::Internal)
    }

    async fn start_interactive_code_conversation(
        &self,
        agent_id: Option<&str>,
        provider_id: &str,
        project_id: &str,
        directory: PathBuf,
        directory_label: Option<String>,
        message: &str,
        computer_use: bool,
    ) -> RemoteResult<Conversation> {
        let chat_key = format!("code_{}", uuid::Uuid::new_v4().simple());
        let conversation_id = agent_conversation_id(&chat_key);
        begin_agent_turn(
            &self.store,
            &chat_key,
            Some(project_id),
            directory_label.as_deref(),
            agent_id,
            provider_id,
            None,
            None,
            None,
            message,
            None,
        )
        .map_err(|_| RemoteError::Internal)?;

        let mut plan = match session::plan_agent_launch(provider_id, &directory, &[], false) {
            Ok(plan) => plan,
            Err(error) => {
                let _ = finish_agent_turn(
                    &self.store,
                    &chat_key,
                    provider_id,
                    None,
                    -1,
                    Some(&error),
                    false,
                );
                return Err(map_agent_start_error(&error));
            }
        };
        plan.project_id = project_id.to_string();
        if computer_use {
            crate::computer_use::apply_to_plan(
                &mut plan,
                crate::computer_use::ComputerUseOrigin::RemoteAgentMode,
            );
        }
        crate::simulator_manager::apply_to_plan(&mut plan);

        let conversation = Arc::new(RemoteConversationBinding {
            store: self.store.clone(),
            chat_key: chat_key.clone(),
            conversation_id: conversation_id.clone(),
            project_id: Some(project_id.to_string()),
            provider_id: provider_id.to_string(),
            accept_output: Mutex::new(false),
            carry: Mutex::new(String::new()),
        });
        let callbacks: Arc<dyn session::SessionEvents> = Arc::new(RemoteSessionEvents {
            events: self.events.clone(),
            conversation: Some(Arc::clone(&conversation)),
        });
        let record = match self.sessions.start_session(
            &plan,
            session::SessionRequest {
                transport: session::SessionTransport::Pty,
                capture_output: true,
                accepts_input: true,
                expose_working_directory: false,
                maximum_concurrent: session::machine_session_capacity(),
                ..Default::default()
            },
            callbacks,
        ) {
            Ok(record) => record,
            Err(error) => {
                let _ = finish_agent_turn(
                    &self.store,
                    &chat_key,
                    provider_id,
                    None,
                    -1,
                    Some(&error),
                    false,
                );
                return Err(map_agent_start_error(&error));
            }
        };
        attach_agent_session(&self.store, &chat_key, &record.id)
            .map_err(|_| RemoteError::Internal)?;

        let sessions = Arc::clone(&self.sessions);
        let store = self.store.clone();
        let provider = provider_id.to_string();
        let key = chat_key.clone();
        let prompt = message.to_string();
        let conversation_output = Arc::clone(&conversation);
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if sessions.output_settled(&record.id, 250) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            if let Ok(mut active) = conversation_output.accept_output.lock() {
                *active = true;
            }
            if let Err(error) = sessions.submit_prompt(&record.id, &prompt) {
                let _ = finish_agent_turn(
                    &store,
                    &key,
                    &provider,
                    Some(&record.id),
                    -1,
                    Some(&error),
                    false,
                );
            }
        });

        self.get_session_history(SessionTarget::AgentConversation(conversation_id))
            .await
    }

    async fn start_claude_agent_conversation(
        &self,
        profile: records::AgentProfileRecord,
        agent_id: Option<&str>,
        project_id: Option<&str>,
        working_directory: Option<&Path>,
        working_directory_label: Option<&str>,
        message: &str,
    ) -> RemoteResult<Conversation> {
        let chat_key = format!("mobile_{}", uuid::Uuid::new_v4().simple());
        let conversation_id = agent_conversation_id(&chat_key);
        let prompt = profile
            .brief
            .as_deref()
            .filter(|brief| !brief.trim().is_empty())
            .map(|brief| {
                format!(
                    "Standing instructions for this agent:\n{brief}\n\nUser request:\n{message}"
                )
            })
            .unwrap_or_else(|| message.to_string());
        let flags = if project_id.is_some() {
            crate::models::code_chat_launch_flags(
                profile.model_id.as_deref(),
                profile.effort.as_deref(),
            )
        } else {
            crate::models::chat_launch_flags(
                &profile.provider_id,
                false,
                profile.model_id.as_deref(),
                profile.effort.as_deref(),
            )
        }
        .map_err(|_| RemoteError::SessionUnavailable)?;
        let directory = working_directory.map(Path::to_path_buf).unwrap_or_else(|| {
            self.store
                .root()
                .join("agent-runtime")
                .join(&profile.provider_id)
                .join(&chat_key)
        });
        std::fs::create_dir_all(&directory).map_err(|_| RemoteError::Internal)?;
        let mut plan = session::plan_agent_launch(&profile.provider_id, &directory, &flags, true)
            .map_err(|error| map_agent_start_error(&error))?;
        plan.project_id = project_id.unwrap_or_default().to_string();
        if profile.computer_use {
            crate::computer_use::apply_to_plan(
                &mut plan,
                crate::computer_use::ComputerUseOrigin::RemoteAgentMode,
            );
        }
        crate::simulator_manager::apply_to_plan(&mut plan);
        begin_agent_turn(
            &self.store,
            &chat_key,
            project_id,
            working_directory_label,
            agent_id,
            &profile.provider_id,
            profile.model_id.as_deref(),
            profile.effort.as_deref(),
            None,
            message,
            None,
        )
        .map_err(|_| RemoteError::Internal)?;
        let conversation = Arc::new(RemoteConversationBinding {
            store: self.store.clone(),
            chat_key: chat_key.clone(),
            conversation_id: conversation_id.clone(),
            project_id: project_id.map(str::to_string),
            provider_id: profile.provider_id.clone(),
            accept_output: Mutex::new(false),
            carry: Mutex::new(String::new()),
        });
        let callbacks: Arc<dyn session::SessionEvents> = Arc::new(RemoteSessionEvents {
            events: self.events.clone(),
            conversation: Some(Arc::clone(&conversation)),
        });
        let record = match self.sessions.start_session(
            &plan,
            session::SessionRequest {
                transport: session::SessionTransport::Pipes,
                expose_working_directory: false,
                maximum_concurrent: session::machine_session_capacity(),
                ..Default::default()
            },
            callbacks,
        ) {
            Ok(record) => record,
            Err(error) => {
                let _ = finish_agent_turn(
                    &self.store,
                    &chat_key,
                    &profile.provider_id,
                    None,
                    -1,
                    Some(&error),
                    false,
                );
                return Err(map_agent_start_error(&error));
            }
        };
        attach_agent_session(&self.store, &chat_key, &record.id)
            .map_err(|_| RemoteError::Internal)?;
        if let Ok(mut active) = conversation.accept_output.lock() {
            *active = true;
        }
        if let Err(error) = self
            .sessions
            .write_input(&record.id, &claude_stream_input(&prompt, true))
        {
            let _ = finish_agent_turn(
                &self.store,
                &chat_key,
                &profile.provider_id,
                Some(&record.id),
                -1,
                Some(&error),
                false,
            );
            return Err(map_agent_start_error(&error));
        }
        self.get_session_history(SessionTarget::AgentConversation(conversation_id))
            .await
    }

    pub async fn list_agent_run_events(
        &self,
        run_id: &str,
    ) -> RemoteResult<Vec<AgentEventSummary>> {
        let workspace = self.store.load()?;
        if !workspace.agent_runs.iter().any(|run| run.id == run_id) {
            return Err(RemoteError::SessionNotFound);
        }
        Ok(records::events_for_run(&workspace, run_id)
            .iter()
            .map(AgentEventSummary::from)
            .collect())
    }

    pub async fn list_attention(&self) -> RemoteResult<Vec<RemoteAttentionItem>> {
        let workspace = self.store.load()?;
        let mut items = Vec::new();

        for request in workspace.manager_requests.iter().filter(|request| {
            matches!(
                request.status,
                crate::manager::ManagerRequestStatus::Proposed
                    | crate::manager::ManagerRequestStatus::Blocked
            )
        }) {
            let task_count = workspace
                .manager_task_graphs
                .iter()
                .find(|graph| graph.manager_request_id == request.id)
                .map(|graph| graph.tasks.len())
                .unwrap_or(0);
            let (kind, title, detail, blocking) = match request.status {
                crate::manager::ManagerRequestStatus::Proposed => (
                    "manager-approval",
                    "ProofSwarm plan ready for approval",
                    format!("{task_count} assignment(s) are waiting for your review."),
                    true,
                ),
                _ => (
                    "manager-blocked",
                    "ProofSwarm plan needs attention",
                    "The plan is blocked and has not sent more work.".to_string(),
                    true,
                ),
            };
            items.push(RemoteAttentionItem {
                id: request.id.clone(),
                project_id: request.project_id.clone(),
                kind: kind.to_string(),
                title: title.to_string(),
                detail,
                request_id: Some(request.id.clone()),
                blocking,
                requires_shared_folder_acknowledgement: workspace
                    .manager_task_graphs
                    .iter()
                    .find(|graph| graph.manager_request_id == request.id)
                    .is_some_and(|graph| graph.requires_shared_folder_acknowledgement),
                created_at: request.updated_at,
                options: Vec::new(),
            });
        }

        for question in workspace
            .manager_clarifications
            .iter()
            .filter(|question| !question.is_answered())
        {
            let Some(request) = workspace
                .manager_requests
                .iter()
                .find(|request| request.id == question.request_id)
            else {
                continue;
            };
            items.push(RemoteAttentionItem {
                id: question.id.clone(),
                project_id: request.project_id.clone(),
                kind: "manager-question".to_string(),
                title: bounded_text(&question.question, 500),
                detail: bounded_text(&question.description, 1_000),
                request_id: Some(question.request_id.clone()),
                blocking: question.blocking,
                requires_shared_folder_acknowledgement: false,
                created_at: question.created_at,
                options: question
                    .options
                    .iter()
                    .take(20)
                    .map(|option| RemoteAttentionOption {
                        id: bounded_text(&option.id, 128),
                        label: bounded_text(&option.label, 300),
                        description: bounded_text(&option.description, 500),
                    })
                    .collect(),
            });
        }

        for brain in workspace.manager_brain_sessions.iter().filter(|brain| {
            matches!(
                brain.status,
                crate::brain::ManagerBrainSessionStatus::AuthenticationRequired
                    | crate::brain::ManagerBrainSessionStatus::NeedsUserInput
                    | crate::brain::ManagerBrainSessionStatus::UsageLimitReached
                    | crate::brain::ManagerBrainSessionStatus::Failed
            )
        }) {
            let (kind, title, default_detail) = match brain.status {
                crate::brain::ManagerBrainSessionStatus::AuthenticationRequired => (
                    "manager-authentication",
                    "Manager needs authentication",
                    "Open the Manager terminal and complete its sign-in step.",
                ),
                crate::brain::ManagerBrainSessionStatus::NeedsUserInput => (
                    "manager-brain-input",
                    "Manager needs attention",
                    "Review the Manager question before planning continues.",
                ),
                crate::brain::ManagerBrainSessionStatus::UsageLimitReached => (
                    "manager-usage-limit",
                    "Manager usage limit reached",
                    "Choose another configured planning runtime on Desktop.",
                ),
                _ => (
                    "manager-failure",
                    "Manager needs attention",
                    "The planning session ended before producing a usable plan.",
                ),
            };
            let detail = brain
                .failure_summary
                .as_deref()
                .map(|summary| bounded_text(summary, 1_000))
                .filter(|summary| !summary.is_empty())
                .unwrap_or_else(|| default_detail.to_string());
            items.push(RemoteAttentionItem {
                id: brain.id.clone(),
                project_id: brain.project_id.clone(),
                kind: kind.to_string(),
                title: title.to_string(),
                detail,
                request_id: Some(brain.manager_request_id.clone()),
                blocking: true,
                requires_shared_folder_acknowledgement: false,
                created_at: brain.ended_at.unwrap_or(brain.started_at),
                options: Vec::new(),
            });
        }

        items.sort_by(|left, right| {
            right
                .created_at
                .cmp(&left.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        items.truncate(100);
        Ok(items)
    }

    pub async fn get_session(&self, target: SessionTarget) -> RemoteResult<SessionDetail> {
        match target {
            SessionTarget::RuntimeSession(id) => self
                .sessions
                .get_session(&id)
                .map(|session| SessionDetail::Runtime {
                    session: runtime_session_summary(&session),
                })
                .ok_or(RemoteError::SessionNotFound),
            SessionTarget::AgentRun(id) => {
                let workspace = self.store.load()?;
                workspace
                    .agent_runs
                    .iter()
                    .find(|run| run.id == id)
                    .map(|run| SessionDetail::AgentRun {
                        run: agent_run_summary(run),
                    })
                    .ok_or(RemoteError::SessionNotFound)
            }
            SessionTarget::AgentConversation(id) => {
                let workspace = self.store.load()?;
                workspace
                    .agent_conversations
                    .iter()
                    .find(|conversation| conversation.id == id)
                    .map(|conversation| SessionDetail::AgentConversation {
                        conversation: conversation_dto(&workspace, conversation),
                    })
                    .ok_or(RemoteError::ConversationNotFound)
            }
        }
    }

    pub async fn get_session_history(&self, target: SessionTarget) -> RemoteResult<Conversation> {
        match target {
            SessionTarget::AgentConversation(id) => {
                let workspace = self.store.load()?;
                workspace
                    .agent_conversations
                    .iter()
                    .find(|conversation| conversation.id == id)
                    .map(|conversation| conversation_dto(&workspace, conversation))
                    .ok_or(RemoteError::ConversationNotFound)
            }
            SessionTarget::RuntimeSession(_) | SessionTarget::AgentRun(_) => {
                // Terminal bytes and AgentRun operational events are not a chat
                // transcript. Returning an empty invented conversation would
                // make a reconnecting client believe history existed.
                Err(RemoteError::SessionUnavailable)
            }
        }
    }

    pub fn send_runtime_input(&self, session_id: &str, data: &str) -> RemoteResult<()> {
        if data.is_empty() || data.len() > session::MAX_MESSAGE_BYTES {
            return Err(RemoteError::InvalidRequest);
        }
        self.sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        self.sessions
            .write_input(session_id, data.as_bytes())
            .map_err(|_| RemoteError::SessionUnavailable)
    }

    pub fn interrupt_runtime(&self, session_id: &str) -> RemoteResult<()> {
        self.sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        self.sessions
            .interrupt_session(session_id)
            .map_err(|_| RemoteError::SessionUnavailable)
    }

    pub fn resize_runtime(&self, session_id: &str, columns: u16, rows: u16) -> RemoteResult<()> {
        self.sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        self.sessions
            .resize_session(session_id, columns, rows)
            .map_err(|_| RemoteError::SessionUnavailable)
    }

    pub fn get_runtime_output(
        &self,
        session_id: &str,
    ) -> RemoteResult<session::RuntimeOutputReplay> {
        self.sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        let mut replay = self
            .sessions
            .output_replay(session_id)
            .ok_or(RemoteError::SessionUnavailable)?;
        if replay.data.len() > MAX_REMOTE_PAYLOAD_TEXT_BYTES {
            replay.data = tail_text(&replay.data, MAX_REMOTE_PAYLOAD_TEXT_BYTES);
            replay.truncated = true;
        }
        Ok(replay)
    }

    pub async fn list_runtime_models(
        &self,
        session_id: &str,
    ) -> RemoteResult<RemoteRuntimeModelsState> {
        let record = self
            .sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        let models = tokio::task::spawn_blocking(move || codex_models_for_session(&record))
            .await
            .map_err(|_| RemoteError::Internal)??;
        runtime_models_state(&self.sessions, session_id, models)
    }

    async fn start_claude_session_for_conversation(
        &self,
        conversation: &records::AgentConversationRecord,
    ) -> RemoteResult<String> {
        let workspace = self.store.load()?;
        let profile = conversation
            .agent_id
            .as_deref()
            .and_then(|agent_id| {
                workspace
                    .agent_profiles
                    .iter()
                    .find(|profile| profile.id == agent_id)
                    .cloned()
            })
            .unwrap_or_else(|| records::AgentProfileRecord {
                id: conversation.agent_id.clone().unwrap_or_default(),
                name: "Claude Code".to_string(),
                persona_id: None,
                provider_id: conversation.provider_id.clone(),
                model_id: conversation.model_id.clone(),
                effort: conversation.effort.clone(),
                brief: None,
                computer_use: false,
                created_at: 0,
                updated_at: 0,
            });
        let flags = if conversation.project_id.is_some() {
            crate::models::code_chat_launch_flags(
                conversation.model_id.as_deref(),
                conversation.effort.as_deref(),
            )
        } else {
            crate::models::chat_launch_flags(
                &profile.provider_id,
                false,
                conversation.model_id.as_deref(),
                conversation.effort.as_deref(),
            )
        }
        .map_err(|_| RemoteError::SessionUnavailable)?;
        let directory = if let Some(project_id) = conversation.project_id.as_deref() {
            self.resolve_project_working_directory(
                project_id,
                conversation.working_directory.as_deref().unwrap_or(""),
            )?
            .0
        } else {
            self.store
                .root()
                .join("agent-runtime")
                .join(&conversation.provider_id)
                .join(&conversation.frontend_chat_key)
        };
        std::fs::create_dir_all(&directory).map_err(|_| RemoteError::Internal)?;
        let mut plan = session::plan_agent_launch(&profile.provider_id, &directory, &flags, true)
            .map_err(|error| map_agent_start_error(&error))?;
        plan.project_id = conversation.project_id.clone().unwrap_or_default();
        if profile.computer_use {
            crate::computer_use::apply_to_plan(
                &mut plan,
                crate::computer_use::ComputerUseOrigin::RemoteAgentMode,
            );
        }
        crate::simulator_manager::apply_to_plan(&mut plan);

        let binding = Arc::new(RemoteConversationBinding {
            store: self.store.clone(),
            chat_key: conversation.frontend_chat_key.clone(),
            conversation_id: conversation.id.clone(),
            project_id: conversation.project_id.clone(),
            provider_id: profile.provider_id.clone(),
            accept_output: Mutex::new(false),
            carry: Mutex::new(String::new()),
        });
        let callbacks: Arc<dyn session::SessionEvents> = Arc::new(RemoteSessionEvents {
            events: self.events.clone(),
            conversation: Some(Arc::clone(&binding)),
        });
        let record = self
            .sessions
            .start_session(
                &plan,
                session::SessionRequest {
                    transport: session::SessionTransport::Pipes,
                    expose_working_directory: false,
                    maximum_concurrent: session::machine_session_capacity(),
                    ..Default::default()
                },
                callbacks,
            )
            .map_err(|error| map_agent_start_error(&error))?;
        attach_agent_session(&self.store, &conversation.frontend_chat_key, &record.id)
            .map_err(|_| RemoteError::Internal)?;
        if let Err(error) = self
            .sessions
            .write_input(&record.id, &claude_initialize_input())
        {
            let _ = finish_agent_turn(
                &self.store,
                &conversation.frontend_chat_key,
                &profile.provider_id,
                Some(&record.id),
                -1,
                Some(&error),
                false,
            );
            return Err(map_agent_start_error(&error));
        }
        if let Ok(mut active) = binding.accept_output.lock() {
            *active = true;
        }
        Ok(record.id)
    }

    async fn start_interactive_code_session(
        &self,
        conversation: &records::AgentConversationRecord,
    ) -> RemoteResult<String> {
        let workspace = self.store.load()?;
        let (directory, _) = match conversation.project_id.as_deref() {
            Some(project_id) => self.resolve_project_working_directory(
                project_id,
                conversation.working_directory.as_deref().unwrap_or(""),
            )?,
            None => (
                self.store
                    .root()
                    .join("agent-runtime")
                    .join(&conversation.provider_id)
                    .join(&conversation.frontend_chat_key),
                None,
            ),
        };
        let mut plan =
            session::plan_agent_launch(&conversation.provider_id, &directory, &[], false)
                .map_err(|error| map_agent_start_error(&error))?;
        plan.project_id = conversation.project_id.clone().unwrap_or_default();
        let computer_use = conversation.agent_id.as_deref().and_then(|agent_id| {
            workspace
                .agent_profiles
                .iter()
                .find(|profile| profile.id == agent_id)
                .map(|profile| profile.computer_use)
        }) == Some(true);
        if computer_use {
            crate::computer_use::apply_to_plan(
                &mut plan,
                crate::computer_use::ComputerUseOrigin::RemoteAgentMode,
            );
        }
        crate::simulator_manager::apply_to_plan(&mut plan);

        let binding = Arc::new(RemoteConversationBinding {
            store: self.store.clone(),
            chat_key: conversation.frontend_chat_key.clone(),
            conversation_id: conversation.id.clone(),
            project_id: conversation.project_id.clone(),
            provider_id: conversation.provider_id.clone(),
            accept_output: Mutex::new(false),
            carry: Mutex::new(String::new()),
        });
        let callbacks: Arc<dyn session::SessionEvents> = Arc::new(RemoteSessionEvents {
            events: self.events.clone(),
            conversation: Some(Arc::clone(&binding)),
        });
        let record = self
            .sessions
            .start_session(
                &plan,
                session::SessionRequest {
                    transport: session::SessionTransport::Pty,
                    capture_output: true,
                    accepts_input: true,
                    expose_working_directory: false,
                    maximum_concurrent: session::machine_session_capacity(),
                    ..Default::default()
                },
                callbacks,
            )
            .map_err(|error| map_agent_start_error(&error))?;
        attach_agent_session(&self.store, &conversation.frontend_chat_key, &record.id)
            .map_err(|_| RemoteError::Internal)?;

        let sessions = Arc::clone(&self.sessions);
        let session_id = record.id.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if sessions.output_settled(&session_id, 250) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
        .await;
        if let Ok(mut active) = binding.accept_output.lock() {
            *active = true;
        }
        Ok(record.id)
    }

    pub async fn select_runtime_model(
        &self,
        session_id: &str,
        model_id: &str,
        effort: Option<&str>,
    ) -> RemoteResult<RemoteRuntimeModelsState> {
        if !valid_catalog_token(model_id, MAX_REMOTE_MODEL_ID_BYTES) {
            return Err(RemoteError::InvalidRequest);
        }
        let record = self
            .sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        let models = tokio::task::spawn_blocking(move || codex_models_for_session(&record))
            .await
            .map_err(|_| RemoteError::Internal)??;
        let target_index = models
            .iter()
            .position(|model| model.id == model_id)
            .ok_or(RemoteError::InvalidRequest)?;

        let replay = self
            .sessions
            .output_replay(session_id)
            .ok_or(RemoteError::SessionUnavailable)?;
        let (current_model_id, current_effort) = current_codex_model(&replay.data, &models);
        let target_effort =
            target_reasoning_effort(&models[target_index], current_effort.as_deref(), effort)?;
        if current_model_id.as_deref() != Some(model_id)
            || current_effort.as_deref() != Some(target_effort.as_str())
        {
            let sessions = Arc::clone(&self.sessions);
            let session_id = session_id.to_string();
            let models_for_picker = models.clone();
            let target_effort_for_picker = target_effort.clone();
            tokio::task::spawn_blocking(move || {
                select_codex_model_in_pty(
                    &sessions,
                    &session_id,
                    &models_for_picker,
                    target_index,
                    &target_effort_for_picker,
                )
            })
            .await
            .map_err(|_| RemoteError::Internal)??;
        }
        let state = runtime_models_state(&self.sessions, session_id, models)?;
        if state.current_model_id.as_deref() != Some(model_id)
            || state.current_effort.as_deref() != Some(target_effort.as_str())
        {
            return Err(RemoteError::SessionUnavailable);
        }
        Ok(state)
    }

    pub async fn stop_runtime(&self, session_id: &str) -> RemoteResult<()> {
        self.sessions
            .get_session(session_id)
            .ok_or(RemoteError::SessionNotFound)?;
        let manager = self.sessions.clone();
        let events = self.events.clone();
        let id = session_id.to_string();
        tokio::task::spawn_blocking(move || {
            let callbacks: Arc<dyn session::SessionEvents> = Arc::new(RemoteSessionEvents {
                events,
                conversation: None,
            });
            manager
                .stop_session(&id, &callbacks)
                .map_err(|_| RemoteError::SessionUnavailable)
        })
        .await
        .map_err(|_| RemoteError::Internal)?
    }

    pub async fn send_session_message(
        &self,
        target: SessionTarget,
        message: &str,
    ) -> RemoteResult<()> {
        if message.trim().is_empty() || message.len() > session::MAX_MESSAGE_BYTES {
            return Err(RemoteError::InvalidRequest);
        }

        match target {
            SessionTarget::RuntimeSession(id) => {
                let record = self
                    .sessions
                    .get_session(&id)
                    .ok_or(RemoteError::SessionNotFound)?;
                if !record.status.is_live() {
                    return Err(RemoteError::SessionUnavailable);
                }
                self.sessions
                    .submit_prompt(&id, message)
                    .map_err(|_| RemoteError::SessionUnavailable)?;
                self.events.publish(
                    super::events::EventType::UserMessage,
                    Some(&record.project_id),
                    Some(&id),
                    None,
                    None,
                    serde_json::json!({ "content": redact(message) }),
                );
                Ok(())
            }
            SessionTarget::AgentConversation(id) => {
                let workspace = self.store.load()?;
                let conversation = workspace
                    .agent_conversations
                    .iter()
                    .find(|conversation| conversation.id == id)
                    .cloned()
                    .ok_or(RemoteError::ConversationNotFound)?;
                if conversation.provider_id == crate::agents::AGENT_CLAUDE_CODE {
                    let session_id = match conversation.provider_session_id.clone() {
                        Some(session_id) if self.sessions.get_session(&session_id).is_some() => {
                            session_id
                        }
                        _ => {
                            self.start_claude_session_for_conversation(&conversation)
                                .await?
                        }
                    };
                    begin_agent_turn(
                        &self.store,
                        &conversation.frontend_chat_key,
                        conversation.project_id.as_deref(),
                        conversation.working_directory.as_deref(),
                        conversation.agent_id.as_deref(),
                        &conversation.provider_id,
                        conversation.model_id.as_deref(),
                        conversation.effort.as_deref(),
                        Some(&session_id),
                        message,
                        None,
                    )
                    .map_err(|_| RemoteError::Internal)?;
                    if let Err(error) = self
                        .sessions
                        .write_input(&session_id, &claude_stream_input(message, false))
                    {
                        let _ = finish_agent_turn(
                            &self.store,
                            &conversation.frontend_chat_key,
                            &conversation.provider_id,
                            Some(&session_id),
                            -1,
                            Some(&error),
                            false,
                        );
                        return Err(map_agent_start_error(&error));
                    }
                    return Ok(());
                }
                if !matches!(
                    conversation.provider_id.as_str(),
                    crate::agents::AGENT_CODEX_CLI | crate::agents::AGENT_OPENCODE
                ) {
                    let session_id = if let Some(session_id) = conversation
                        .provider_session_id
                        .clone()
                        .filter(|session_id| {
                            self.sessions
                                .get_session(session_id)
                                .is_some_and(|record| record.status.is_live())
                        }) {
                        session_id
                    } else {
                        self.start_interactive_code_session(&conversation).await?
                    };
                    begin_agent_turn(
                        &self.store,
                        &conversation.frontend_chat_key,
                        conversation.project_id.as_deref(),
                        conversation.working_directory.as_deref(),
                        conversation.agent_id.as_deref(),
                        &conversation.provider_id,
                        conversation.model_id.as_deref(),
                        conversation.effort.as_deref(),
                        Some(&session_id),
                        message,
                        None,
                    )
                    .map_err(|_| RemoteError::Internal)?;
                    if self.sessions.submit_prompt(&session_id, message).is_err() {
                        let _ = finish_agent_turn(
                            &self.store,
                            &conversation.frontend_chat_key,
                            &conversation.provider_id,
                            Some(&session_id),
                            -1,
                            Some("The CLI session could not accept the message."),
                            false,
                        );
                        return Err(RemoteError::SessionUnavailable);
                    }
                    self.events.publish(
                        super::events::EventType::UserMessage,
                        conversation.project_id.as_deref(),
                        Some(&session_id),
                        Some(&conversation.id),
                        None,
                        serde_json::json!({ "content": redact(message) }),
                    );
                    return Ok(());
                }
                if conversation.status == records::AgentConversationStatus::Running {
                    return Err(RemoteError::SessionUnavailable);
                }

                let project_id = conversation.project_id.clone();
                let working_directory_label = conversation.working_directory.clone();
                let working_directory = match project_id.as_deref() {
                    Some(project_id) => Some(
                        self.resolve_project_working_directory(
                            project_id,
                            working_directory_label.as_deref().unwrap_or(""),
                        )?
                        .0,
                    ),
                    _ => None,
                };
                let request = agent_chat::AgentChatTurnRequest {
                    chat_key: conversation.frontend_chat_key,
                    project_id,
                    working_directory,
                    working_directory_label,
                    agent_id: conversation.agent_id.clone(),
                    provider_id: conversation.provider_id,
                    model: conversation.model_id,
                    effort: conversation.effort,
                    session_id: conversation.provider_session_id,
                    message: message.to_string(),
                    display_text: message.to_string(),
                    skill_metadata: None,
                    from_remote: true,
                    computer_use: workspace
                        .agent_profiles
                        .iter()
                        .find(|profile| {
                            Some(profile.id.as_str()) == conversation.agent_id.as_deref()
                        })
                        .is_some_and(|profile| profile.computer_use),
                };
                let store = self.store.clone();
                let on_line: Arc<dyn Fn(AgentChatLine) + Send + Sync> = Arc::new(|_| {});
                let on_done: Arc<dyn Fn(AgentChatTurnDone) + Send + Sync> = Arc::new(|_| {});

                agent_chat::start_turn(
                    self.store.root().to_path_buf(),
                    store,
                    request,
                    self.events.clone(),
                    on_line,
                    on_done,
                )
                .map_err(|error| map_agent_start_error(&error))
            }
            SessionTarget::AgentRun(_) => Err(RemoteError::SessionUnavailable),
        }
    }

    pub fn stop_agent_conversation(&self, conversation_id: &str) -> RemoteResult<()> {
        if conversation_id.is_empty() {
            return Err(RemoteError::InvalidRequest);
        }
        let workspace = self.store.load()?;
        let conversation = workspace
            .agent_conversations
            .iter()
            .find(|conversation| conversation.id == conversation_id)
            .cloned()
            .ok_or(RemoteError::ConversationNotFound)?;
        if conversation.provider_session_id.is_none()
            && conversation.status == records::AgentConversationStatus::Idle
        {
            return Ok(());
        }
        let resident_session = conversation.provider_id == crate::agents::AGENT_CLAUDE_CODE;
        if conversation.status != records::AgentConversationStatus::Running && !resident_session {
            return Err(RemoteError::SessionUnavailable);
        }
        if conversation.provider_id == crate::agents::AGENT_CLAUDE_CODE
            || !matches!(
                conversation.provider_id.as_str(),
                crate::agents::AGENT_CODEX_CLI | crate::agents::AGENT_OPENCODE
            )
        {
            if let Some(session_id) = conversation.provider_session_id {
                let events = self.events.clone();
                let callbacks: Arc<dyn session::SessionEvents> = Arc::new(RemoteSessionEvents {
                    events,
                    conversation: None,
                });
                let _ = self.sessions.stop_session(&session_id, &callbacks);
            }
            return Ok(());
        }

        agent_chat::agent_chat_stop(conversation.frontend_chat_key)
            .map_err(|_| RemoteError::Internal)
    }

    #[cfg(test)]
    #[allow(dead_code)]
    fn store(&self) -> &WorkspaceStore {
        &self.store
    }
}

fn bounded_text(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_string();
    }
    let end = value
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= max_bytes)
        .unwrap_or(value.len());
    value[..end].to_string()
}

fn remote_text(value: &str, max_bytes: usize) -> String {
    let redacted = redact(value);
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let without_home = match home.as_ref().and_then(|path| path.to_str()) {
        Some(path) if !path.is_empty() => redacted.replace(path, "<hidden path>"),
        _ => redacted,
    };
    bounded_text(&hide_absolute_path_tokens(&without_home), max_bytes)
}

fn hide_absolute_path_tokens(value: &str) -> String {
    fn looks_absolute(token: &str) -> bool {
        let candidate = token.trim_matches(|character: char| {
            matches!(
                character,
                '`' | '\'' | '"' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';'
            )
        });
        let unix =
            candidate.starts_with('/') && candidate.get(1..).is_some_and(|rest| rest.contains('/'));
        let bytes = candidate.as_bytes();
        let windows = bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\');
        unix || windows
    }

    let mut output = String::with_capacity(value.len());
    let mut token_start = 0;
    for (index, character) in value.char_indices() {
        if !character.is_whitespace() {
            continue;
        }
        if token_start < index {
            let token = &value[token_start..index];
            if looks_absolute(token) {
                output.push_str("<hidden path>");
            } else {
                output.push_str(token);
            }
        }
        output.push(character);
        token_start = index + character.len_utf8();
    }
    if token_start < value.len() {
        let token = &value[token_start..];
        if looks_absolute(token) {
            output.push_str("<hidden path>");
        } else {
            output.push_str(token);
        }
    }
    output
}

fn enum_string<T: serde::Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

pub(crate) fn automation_record_dto(
    record: &crate::automations::AutomationRecord,
) -> RemoteAutomationRecord {
    let prompt = remote_text(&record.prompt, 8 * 1024);
    RemoteAutomationRecord {
        id: bounded_text(&record.id, 160),
        project_id: bounded_text(&record.project_id, 160),
        name: remote_text(&record.name, 240),
        prompt_truncated: prompt.len() < redact(&record.prompt).len(),
        prompt,
        runtime_id: bounded_text(&record.runtime_id, 160),
        skill_id: record
            .skill_id
            .as_deref()
            .map(|value| bounded_text(value, 200)),
        skill_digest: record
            .skill_digest
            .as_deref()
            .map(|value| bounded_text(value, 128)),
        precheck: record
            .precheck
            .as_deref()
            .map(|value| remote_text(value, 2 * 1024)),
        precheck_timeout_ms: record.precheck_timeout_ms,
        schedule: record
            .schedule
            .as_ref()
            .map(|schedule| RemoteAutomationSchedule {
                days: schedule.days.clone(),
                hour: schedule.hour,
                minute: schedule.minute,
                interval_minutes: schedule.interval_minutes,
            }),
        grace_ms: record.grace_ms,
        session_mode: enum_string(record.session_mode),
        max_retries: record.max_retries,
        max_runtime_ms: record.max_runtime_ms,
        max_changed_files: record.max_changed_files,
        permissions: RemoteAutomationPermissions {
            modify_files: record.permissions.modify_files,
            run_gate_commands: record.permissions.run_gate_commands,
        },
        enabled: record.enabled,
        created_at: record.created_at,
        updated_at: record.updated_at,
        last_run_at: record.last_run_at,
        next_run_at: record.next_run_at,
    }
}

fn automation_timeline_dto(
    timeline: &[crate::automations::AutomationTimelineEvent],
) -> (Vec<RemoteAutomationTimelineEvent>, bool) {
    let truncated = timeline.len() > MAX_REMOTE_AUTOMATION_TIMELINE;
    let start = timeline
        .len()
        .saturating_sub(MAX_REMOTE_AUTOMATION_TIMELINE);
    (
        timeline[start..]
            .iter()
            .map(|event| RemoteAutomationTimelineEvent {
                at: event.at,
                kind: bounded_text(&event.kind, 80),
                message: remote_text(&event.message, 1_000),
            })
            .collect(),
        truncated,
    )
}

pub(crate) fn automation_run_dto(
    run: &crate::automations::AutomationRunRecord,
) -> RemoteAutomationRun {
    let (timeline, timeline_truncated) = automation_timeline_dto(&run.timeline);
    RemoteAutomationRun {
        id: bounded_text(&run.id, 160),
        automation_id: bounded_text(&run.automation_id, 160),
        project_id: bounded_text(&run.project_id, 160),
        trigger: bounded_text(&run.trigger, 80),
        status: enum_string(run.status),
        attempt: run.attempt,
        max_attempts: run.max_attempts,
        started_at: run.started_at,
        finished_at: run.finished_at,
        branch: bounded_text(&run.branch, 240),
        base_commit: bounded_text(&run.base_commit, 160),
        files_changed: run.files_changed,
        failure_reason: run
            .failure_reason
            .as_deref()
            .map(|value| remote_text(value, 1_500)),
        agent_summary: run
            .agent_summary
            .as_deref()
            .map(|value| remote_text(value, 4 * 1024)),
        cost_usd: run.cost_usd,
        snapshot_commit: run
            .snapshot_commit
            .as_deref()
            .map(|value| bounded_text(value, 160)),
        merge_commit: run
            .merge_commit
            .as_deref()
            .map(|value| bounded_text(value, 160)),
        timeline,
        timeline_truncated,
    }
}

pub(crate) fn automations_state_dto(state: crate::AutomationsState) -> RemoteAutomationsState {
    let automations_truncated = state.automations.len() > MAX_REMOTE_AUTOMATIONS;
    let runs_truncated = state.runs.len() > MAX_REMOTE_AUTOMATION_RUNS;
    let automations: Vec<_> = state
        .automations
        .iter()
        .take(MAX_REMOTE_AUTOMATIONS)
        .map(automation_record_dto)
        .collect();
    let allowed_ids: std::collections::BTreeSet<_> = automations
        .iter()
        .map(|record| record.id.as_str())
        .collect();
    let stats = state
        .stats
        .into_iter()
        .filter(|(id, _)| allowed_ids.contains(id.as_str()))
        .map(|(id, stats)| {
            (
                id,
                RemoteAutomationStats {
                    total_runs: stats.total_runs,
                    passed_runs: stats.passed_runs,
                    failed_runs: stats.failed_runs,
                    average_duration_ms: stats.average_duration_ms,
                    last_success_at: stats.last_success_at,
                    last_failure_at: stats.last_failure_at,
                },
            )
        })
        .collect();
    RemoteAutomationsState {
        automations,
        runs: state
            .runs
            .iter()
            .take(MAX_REMOTE_AUTOMATION_RUNS)
            .map(automation_run_dto)
            .collect(),
        stats,
        automations_truncated,
        runs_truncated,
    }
}

pub(crate) fn automation_proof_dto(
    proof: crate::automations::AutomationProof,
) -> RemoteAutomationProof {
    let checks_truncated = proof.checks.len() > MAX_REMOTE_AUTOMATION_CHECKS;
    let files_truncated = proof.files.len() > MAX_REMOTE_AUTOMATION_FILES;
    let (timeline, timeline_truncated) = automation_timeline_dto(&proof.timeline);
    RemoteAutomationProof {
        run_id: bounded_text(&proof.run_id, 160),
        automation_name: remote_text(&proof.automation_name, 240),
        status: enum_string(proof.status),
        verdict: remote_text(&proof.verdict, 1_500),
        attempts: proof.attempts,
        max_attempts: proof.max_attempts,
        duration_ms: proof.duration_ms,
        started_at: proof.started_at,
        trigger: bounded_text(&proof.trigger, 80),
        checks: proof
            .checks
            .into_iter()
            .take(MAX_REMOTE_AUTOMATION_CHECKS)
            .map(|check| RemoteAutomationProofCheck {
                name: remote_text(&check.name, 240),
                status: bounded_text(&check.status, 80),
                summary: remote_text(&check.summary, 1_500),
                duration_ms: check.duration_ms,
            })
            .collect(),
        checks_truncated,
        files: proof
            .files
            .into_iter()
            .take(MAX_REMOTE_AUTOMATION_FILES)
            .map(|file| RemoteAutomationProofFile {
                path: if Path::new(&file.path).is_absolute() {
                    "<hidden path>".to_string()
                } else {
                    bounded_text(&file.path, 1_024)
                },
                additions: file.additions,
                deletions: file.deletions,
            })
            .collect(),
        files_truncated,
        files_changed: proof.files_changed,
        agent_summary: proof
            .agent_summary
            .as_deref()
            .map(|value| remote_text(value, 4 * 1024)),
        cost_usd: proof.cost_usd,
        base_commit: bounded_text(&proof.base_commit, 160),
        branch: bounded_text(&proof.branch, 240),
        timeline,
        timeline_truncated,
    }
}

pub(crate) fn token_activity_dto(
    snapshot: crate::token_activity::TokenActivitySnapshot,
) -> RemoteTokenActivitySnapshot {
    let records_truncated = snapshot.records.len() > MAX_REMOTE_TOKEN_RECORDS;
    let start = snapshot
        .records
        .len()
        .saturating_sub(MAX_REMOTE_TOKEN_RECORDS);
    RemoteTokenActivitySnapshot {
        scanned_at: snapshot.scanned_at,
        records: snapshot.records[start..]
            .iter()
            .map(|record| RemoteTokenActivityRecord {
                provider_id: bounded_text(&record.provider_id, 160),
                tokens: record.tokens,
                timestamp: record.timestamp,
            })
            .collect(),
        providers: snapshot
            .providers
            .into_iter()
            .take(64)
            .map(|provider| RemoteTokenActivityProvider {
                provider_id: bounded_text(&provider.provider_id, 160),
                display_name: remote_text(&provider.display_name, 240),
                icon_key: bounded_text(&provider.icon_key, 120),
                data_available: provider.data_available,
                note: provider
                    .note
                    .as_deref()
                    .map(|value| remote_text(value, 500)),
            })
            .collect(),
        records_truncated,
    }
}

pub(crate) fn skills_list_dto(skills: Vec<crate::skills::InstalledSkill>) -> RemoteSkillsList {
    let truncated = skills.len() > MAX_REMOTE_SKILLS;
    RemoteSkillsList {
        skills: skills
            .into_iter()
            .take(MAX_REMOTE_SKILLS)
            .map(|skill| RemoteSkill {
                id: bounded_text(&skill.id, 200),
                name: remote_text(&skill.name, 240),
                description: remote_text(&skill.description, 1_500),
                slash_command: bounded_text(&skill.slash_command, 240),
                aliases: skill
                    .aliases
                    .into_iter()
                    .take(MAX_REMOTE_SKILL_ALIASES)
                    .map(|alias| bounded_text(&alias, 240))
                    .collect(),
                content_digest: bounded_text(&skill.content_digest, 128),
                source_kind: enum_string(skill.source_kind),
                conflicts: skill
                    .conflicts
                    .into_iter()
                    .take(MAX_REMOTE_SKILL_CONFLICTS)
                    .map(|conflict| RemoteSkillConflict {
                        skill_id: bounded_text(&conflict.skill_id, 200),
                        name: remote_text(&conflict.name, 240),
                        slash_command: bounded_text(&conflict.slash_command, 240),
                        content_digest: bounded_text(&conflict.content_digest, 128),
                    })
                    .collect(),
                availability: skill
                    .availability
                    .into_iter()
                    .take(MAX_REMOTE_SKILL_AVAILABILITY)
                    .map(|entry| RemoteSkillAvailability {
                        provider_id: bounded_text(&entry.provider_id, 160),
                        provider_name: remote_text(&entry.provider_name, 240),
                        status: enum_string(entry.status),
                        delivery: enum_string(entry.delivery),
                        usable: entry.usable,
                        supports_arguments: entry.supports_arguments,
                        reload: remote_text(&entry.reload, 500),
                        documentation_url: bounded_text(&entry.documentation_url, 1_024),
                        reason: remote_text(&entry.reason, 1_000),
                    })
                    .collect(),
            })
            .collect(),
        truncated,
    }
}

pub(crate) fn plugins_state_dto(view: crate::plugins::PluginsView) -> RemotePluginsState {
    let entries_truncated = view.entries.len() > MAX_REMOTE_PLUGIN_ENTRIES;
    let connections_truncated = view.connections.len() > MAX_REMOTE_PLUGIN_CONNECTIONS;
    RemotePluginsState {
        store_available: view.store_available,
        entries: view
            .entries
            .into_iter()
            .take(MAX_REMOTE_PLUGIN_ENTRIES)
            .map(|entry| RemotePluginEntry {
                id: bounded_text(&entry.id, 200),
                display_name: remote_text(&entry.display_name, 240),
                summary: remote_text(&entry.summary, 1_000),
                category: bounded_text(entry.category, 80),
                auth_kind: enum_string(entry.auth_kind),
                flow: enum_string(entry.flow),
                endpoint_configurable: entry.endpoint_configurable,
                documentation_url: bounded_text(entry.documentation_url, 1_024),
                permissions: entry
                    .permissions
                    .into_iter()
                    .take(MAX_REMOTE_PLUGIN_PERMISSIONS)
                    .map(|value| remote_text(value, 300))
                    .collect(),
            })
            .collect(),
        connections: view
            .connections
            .into_iter()
            .take(MAX_REMOTE_PLUGIN_CONNECTIONS)
            .map(|connection| RemotePluginConnection {
                plugin_id: bounded_text(&connection.plugin_id, 200),
                connected_at: connection.connected_at,
                auth_kind: enum_string(connection.auth_kind),
                status: enum_string(connection.status),
                account_label: connection
                    .account_label
                    .as_deref()
                    .map(|value| remote_text(value, 300)),
            })
            .collect(),
        enabled_agents: view
            .enabled_agents
            .into_iter()
            .take(MAX_REMOTE_PLUGIN_ENTRIES)
            .map(|(plugin_id, agents)| {
                (
                    bounded_text(&plugin_id, 200),
                    agents
                        .into_iter()
                        .take(32)
                        .map(|agent| bounded_text(&agent, 160))
                        .collect(),
                )
            })
            .collect(),
        entries_truncated,
        connections_truncated,
    }
}

fn safe_relative_working_dir(root: &Path, working_dir: Option<&str>) -> Option<String> {
    let working_dir = Path::new(working_dir?);
    let relative = working_dir.strip_prefix(root).ok()?;
    if relative.components().any(|component| {
        matches!(
            component,
            std::path::Component::Prefix(_)
                | std::path::Component::RootDir
                | std::path::Component::ParentDir
        )
    }) || relative.as_os_str().is_empty()
    {
        return None;
    }
    let value = relative.to_string_lossy().replace('\\', "/");
    (value.len() <= 1_024 && !value.is_empty()).then_some(value)
}

fn swarm_dashboard_dto(
    workspace: &records::Workspace,
    sessions: &SessionManager,
    configuration: &crate::workspaces::WorkspaceConfiguration,
) -> RemoteResult<RemoteSwarmDashboard> {
    let project_name = workspace
        .projects
        .iter()
        .find(|project| project.id == configuration.project_id)
        .map(|project| project.name.clone())
        .unwrap_or_else(|| "Project unavailable".to_string());
    let run = workspace
        .swarm_runs
        .iter()
        .filter(|run| run.workspace_configuration_id == configuration.id)
        .max_by_key(|run| run.created_at)
        .cloned();
    let run_id = run.as_ref().map(|run| run.id.as_str());
    let agents = workspace
        .swarm_agents
        .iter()
        .filter(|agent| run_id == Some(agent.swarm_id.as_str()))
        .take(100)
        .map(|agent| RemoteSwarmAgent {
            id: agent.id.clone(),
            task_id: agent.task_id.clone(),
            handle: bounded_text(&agent.handle, 128),
            role: enum_name(agent.role),
            status: enum_name(agent.status),
            runtime_id: bounded_text(&agent.runtime_id, 160),
            model_id: agent
                .model_id
                .as_deref()
                .map(|model| bounded_text(model, 160)),
            terminal_configuration_id: agent.terminal_configuration_id.clone(),
            runtime_session_id: agent.runtime_session_id.clone(),
            last_activity_at: agent.last_activity_at,
            pinned: agent.pinned,
        })
        .collect::<Vec<_>>();
    let agent_handles: std::collections::HashMap<_, _> = agents
        .iter()
        .map(|agent| (agent.id.as_str(), agent.handle.as_str()))
        .collect();
    let tasks = workspace
        .swarm_tasks
        .iter()
        .filter(|task| run_id == Some(task.swarm_id.as_str()))
        .take(200)
        .map(|task| RemoteSwarmTask {
            id: task.id.clone(),
            title: bounded_text(&task.title, 300),
            role: enum_name(task.role),
            status: enum_name(task.status),
            dependencies: task.dependencies.iter().take(32).cloned().collect(),
            retry_count: task.retry_count,
            verified_commit: task.verified_commit.clone(),
            updated_at: task.updated_at,
        })
        .collect::<Vec<_>>();
    let mut stored_messages = workspace
        .swarm_messages
        .iter()
        .filter(|message| run_id == Some(message.swarm_id.as_str()))
        .collect::<Vec<_>>();
    stored_messages.sort_by_key(|message| (message.created_at, message.id.clone()));
    let messages = stored_messages
        .into_iter()
        .rev()
        .take(120)
        .rev()
        .map(|message| RemoteSwarmMessage {
            id: message.id.clone(),
            sender_agent_id: message.sender_agent_id.clone(),
            sender_handle: message
                .sender_agent_id
                .as_deref()
                .and_then(|id| agent_handles.get(id).copied())
                .filter(|handle| !handle.is_empty())
                .map(str::to_string),
            user_origin: message.user_origin,
            recipient_agent_ids: message
                .recipient_agent_ids
                .iter()
                .take(100)
                .cloned()
                .collect(),
            recipient_handles: message
                .recipient_agent_ids
                .iter()
                .filter_map(|id| agent_handles.get(id.as_str()).copied())
                .filter(|handle| !handle.is_empty())
                .take(100)
                .map(str::to_string)
                .collect(),
            message_type: enum_name(message.message_type),
            subject: bounded_text(&message.subject, 240),
            content: bounded_text(&redact(&message.content), 8 * 1024),
            priority: enum_name(message.priority),
            created_at: message.created_at,
            acknowledged_at: message.acknowledged_at,
            delivery_state: bounded_text(&message.delivery_state, 80),
        })
        .collect();
    let remote_run = run.map(|run| RemoteSwarmRun {
        id: run.id,
        name: bounded_text(&run.name, 240),
        status: enum_name(run.status),
        mission: bounded_text(&redact(&run.mission), 4 * 1024),
        target_branch: bounded_text(&run.target_branch, 240),
        base_commit: bounded_text(&run.base_commit, 160),
        created_at: run.created_at,
        updated_at: run.updated_at,
        closed_at: run.closed_at,
    });
    let mut workspace_sessions = sessions.sessions_in_workspace(&configuration.id);
    workspace_sessions.sort_by_key(|session| std::cmp::Reverse(session.started_at.unwrap_or(0)));
    let sessions = workspace_sessions
        .into_iter()
        .take(100)
        .map(|session| runtime_session_summary(&session))
        .collect();

    Ok(RemoteSwarmDashboard {
        workspace_configuration_id: configuration.id.clone(),
        workspace_name: bounded_text(&configuration.name, 240),
        project_id: configuration.project_id.clone(),
        project_name: bounded_text(&project_name, 240),
        run: remote_run,
        tasks,
        agents,
        messages,
        sessions,
    })
}

fn proofcheck_workspace_dto(
    workspace: &records::Workspace,
    proofcheck: &crate::proofcheck::workspace::ProofCheckWorkspace,
) -> RemoteProofCheckWorkspace {
    let project = workspace
        .projects
        .iter()
        .find(|project| project.canonical_path == proofcheck.project_dir);
    let root = Path::new(&proofcheck.project_dir);
    let profile = &proofcheck.profile;
    let remote_profile = RemoteProofCheckProfile {
        project_type: enum_name(profile.project_type),
        frameworks: profile
            .frameworks
            .iter()
            .take(32)
            .map(|value| bounded_text(value, 120))
            .collect(),
        languages: profile
            .languages
            .iter()
            .take(32)
            .map(|value| bounded_text(value, 120))
            .collect(),
        package_managers: profile
            .package_managers
            .iter()
            .take(32)
            .map(|value| bounded_text(value, 120))
            .collect(),
        has_backend: profile.has_backend,
        has_frontend: profile.has_frontend,
        has_database: profile.has_database,
        has_api: profile.has_api,
        has_authentication: profile.has_authentication,
        has_ai: profile.has_ai,
        has_containers: profile.has_containers,
        has_infrastructure: profile.has_infrastructure,
        has_mobile: profile.has_mobile,
        is_git_repo: profile.is_git_repo,
        is_empty: profile.is_empty,
    };
    let scans = proofcheck
        .scans
        .iter()
        .take(40)
        .map(|scan| proofcheck_scan_dto(scan, root))
        .collect();
    RemoteProofCheckWorkspace {
        id: proofcheck.id.clone(),
        name: bounded_text(&proofcheck.name, 240),
        project_id: project.map(|project| project.id.clone()),
        project_name: project.map(|project| bounded_text(&project.name, 240)),
        profile: remote_profile,
        created_at: proofcheck.created_at,
        last_scan_at: proofcheck.last_scan_at,
        folder_accessible: proofcheck.folder_accessible,
        scans,
    }
}

fn proofcheck_scan_dto(
    scan: &crate::proofcheck::scan::ScanRecord,
    root: &Path,
) -> RemoteProofCheckScan {
    let (launch_score, security_score, verdict) = scan
        .breakdown
        .as_ref()
        .map(|breakdown| {
            (
                Some(breakdown.launch_score),
                breakdown.security_score,
                Some(enum_name(breakdown.verdict)),
            )
        })
        .unwrap_or((None, None, None));
    let findings = scan
        .findings
        .iter()
        .take(100)
        .map(|finding| RemoteProofCheckFinding {
            id: finding.id.clone(),
            code: bounded_text(&finding.code, 160),
            category: enum_name(finding.category),
            title: bounded_text(&redact(&finding.title), 300),
            description: bounded_text(&redact(&finding.description), 1_600),
            severity: enum_name(finding.severity),
            confidence: finding.confidence,
            status: enum_name(finding.status),
            triage: enum_name(finding.triage),
            file: finding
                .file
                .as_deref()
                .and_then(|file| safe_relative_proofcheck_file(root, file)),
            start_line: finding.start_line,
            end_line: finding.end_line,
            recommendation: bounded_text(&redact(&finding.recommendation), 1_600),
            created_at: finding.created_at,
        })
        .collect();
    RemoteProofCheckScan {
        id: scan.id.clone(),
        number: scan.number,
        mode: enum_name(scan.mode),
        status: enum_name(scan.status),
        started_at: scan.started_at,
        finished_at: scan.finished_at,
        launch_score,
        security_score,
        verdict,
        summary: scan
            .summary
            .as_deref()
            .map(|summary| bounded_text(&redact(summary), 2_000)),
        files_analyzed: scan.files_analyzed,
        dependencies_checked: scan.dependencies_checked,
        routes_tested: scan.routes_tested,
        findings,
    }
}

fn safe_relative_proofcheck_file(root: &Path, file: &str) -> Option<String> {
    let candidate = Path::new(file);
    let relative = if candidate.is_absolute() {
        candidate.strip_prefix(root).ok()?
    } else {
        candidate
    };
    if relative.components().any(|component| {
        matches!(
            component,
            std::path::Component::Prefix(_)
                | std::path::Component::RootDir
                | std::path::Component::ParentDir
        )
    }) {
        return None;
    }
    let value = relative.to_string_lossy().replace('\\', "/");
    (!value.is_empty() && value.len() <= 1_024).then_some(value)
}

fn claude_stream_input(message: &str, initialize: bool) -> Vec<u8> {
    let mut lines = Vec::with_capacity(if initialize { 2 } else { 1 });
    if initialize {
        lines.push(serde_json::json!({
            "type": "control_request",
            "request_id": format!("proofstack-init-{}", uuid::Uuid::new_v4().simple()),
            "request": { "subtype": "initialize" },
        }));
    }
    lines.push(serde_json::json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": [{ "type": "text", "text": message }],
        },
    }));
    let mut encoded = lines
        .into_iter()
        .map(|line| serde_json::to_string(&line).unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    encoded.push('\n');
    encoded.into_bytes()
}

fn claude_initialize_input() -> Vec<u8> {
    let value = serde_json::json!({
        "type": "control_request",
        "request_id": format!("proofstack-init-{}", uuid::Uuid::new_v4().simple()),
        "request": { "subtype": "initialize" },
    });
    let mut encoded = serde_json::to_string(&value).unwrap_or_default();
    encoded.push('\n');
    encoded.into_bytes()
}

struct RemoteConversationBinding {
    store: WorkspaceStore,
    chat_key: String,
    conversation_id: String,
    project_id: Option<String>,
    provider_id: String,
    accept_output: Mutex<bool>,
    /// Pipes can split a JSON line across several output callbacks. Keep only
    /// the bounded incomplete suffix here; completed assistant messages are
    /// persisted in the workspace record below.
    carry: Mutex<String>,
}

struct RemoteSessionEvents {
    events: Arc<EventHub>,
    conversation: Option<Arc<RemoteConversationBinding>>,
}

impl RemoteSessionEvents {
    fn handle_conversation_output(
        &self,
        binding: &RemoteConversationBinding,
        session_id: &str,
        data: &str,
    ) {
        if !binding
            .accept_output
            .lock()
            .map(|active| *active)
            .unwrap_or(false)
        {
            return;
        }
        if binding.provider_id != crate::agents::AGENT_CLAUDE_CODE {
            let cleaned = agent_chat::strip_terminal_controls(data);
            let cleaned = cleaned.trim_matches(['\n', '\r', ' ']);
            if !cleaned.is_empty() {
                let bounded: String = cleaned.chars().take(64 * 1024).collect();
                let _ = record_agent_line(
                    &binding.store,
                    &binding.chat_key,
                    Some(session_id),
                    Some(&bounded),
                );
                self.events.publish(
                    EventType::AssistantUpdate,
                    binding.project_id.as_deref(),
                    Some(session_id),
                    Some(&binding.conversation_id),
                    None,
                    serde_json::json!({ "content": redact(&bounded) }),
                );
            }
            return;
        }

        const MAX_CARRY_BYTES: usize = 256 * 1024;
        let mut lines = Vec::new();
        if let Ok(mut carry) = binding.carry.lock() {
            carry.push_str(data);
            if carry.len() > MAX_CARRY_BYTES {
                let keep_from = carry.len() - MAX_CARRY_BYTES;
                let boundary = carry
                    .char_indices()
                    .find(|(index, _)| *index >= keep_from)
                    .map(|(index, _)| index)
                    .unwrap_or(0);
                carry.drain(..boundary);
            }
            while let Some(newline) = carry.find('\n') {
                let line = carry[..newline].trim_end_matches('\r').to_string();
                carry.drain(..=newline);
                if !line.trim().is_empty() {
                    lines.push(line);
                }
            }
        }

        for line in lines {
            let value = match serde_json::from_str::<serde_json::Value>(&line) {
                Ok(value) => value,
                Err(_) => continue,
            };
            let kind = value.get("type").and_then(|value| value.as_str());
            let content = agent_chat::assistant_content_from_line(&binding.provider_id, &line);
            let is_final_assistant = binding.provider_id == crate::agents::AGENT_CLAUDE_CODE
                && kind == Some("assistant");

            if let Some(content) = content.as_deref() {
                let event_type = if is_final_assistant {
                    EventType::AssistantMessage
                } else {
                    EventType::AssistantUpdate
                };
                self.events.publish(
                    event_type,
                    binding.project_id.as_deref(),
                    Some(session_id),
                    Some(&binding.conversation_id),
                    None,
                    serde_json::json!({ "content": redact(content) }),
                );
                // Claude emits partial deltas followed by one complete
                // `assistant` record. Persist the complete record once, not
                // every token delta, so reconnecting phones see a normal chat
                // transcript instead of hundreds of tiny bubbles.
                if is_final_assistant {
                    let _ = record_agent_line(
                        &binding.store,
                        &binding.chat_key,
                        Some(session_id),
                        Some(content),
                    );
                }
            }

            if kind == Some("result") {
                let _ = mark_agent_turn_idle(&binding.store, &binding.chat_key);
                self.events.publish(
                    EventType::AgentSessionStatusChanged,
                    binding.project_id.as_deref(),
                    Some(session_id),
                    Some(&binding.conversation_id),
                    None,
                    serde_json::json!({ "status": "connected" }),
                );
                self.events.publish(
                    EventType::AgentTurnCompleted,
                    binding.project_id.as_deref(),
                    Some(session_id),
                    Some(&binding.conversation_id),
                    None,
                    serde_json::json!({ "providerSessionId": session_id }),
                );
            }
        }
    }
}

impl session::SessionEvents for RemoteSessionEvents {
    fn output(&self, event: session::RuntimeOutputEvent) {
        let session_id = event.owner.session_id.clone();
        self.events.publish(
            EventType::RuntimeOutput,
            Some(&event.owner.project_id),
            Some(&session_id),
            None,
            Some(event.sequence),
            serde_json::to_value(&event).unwrap_or_default(),
        );
        if let Some(binding) = self.conversation.as_deref() {
            self.handle_conversation_output(binding, &session_id, &event.data);
        }
    }

    fn status(&self, event: session::RuntimeStatusEvent) {
        let session_id = event.owner.session_id.clone();
        self.events.publish(
            EventType::AgentSessionStatusChanged,
            Some(&event.owner.project_id),
            Some(&session_id),
            None,
            None,
            serde_json::to_value(&event).unwrap_or_default(),
        );
        if let Some(binding) = self.conversation.as_deref() {
            self.events.publish(
                EventType::AgentSessionStatusChanged,
                binding.project_id.as_deref(),
                Some(&session_id),
                Some(&binding.conversation_id),
                None,
                serde_json::json!({
                    "status": serde_json::to_value(event.status).unwrap_or_default(),
                    "summary": redact(&event.summary),
                }),
            );
        }
    }

    fn exited(&self, event: session::RuntimeExitEvent) {
        let session_id = event.owner.session_id.clone();
        self.events.publish(
            EventType::RuntimeSessionExited,
            Some(&event.owner.project_id),
            Some(&session_id),
            None,
            None,
            serde_json::to_value(&event).unwrap_or_default(),
        );
        if let Some(binding) = self.conversation.as_deref() {
            let cancelled = event
                .termination_reason
                .to_ascii_lowercase()
                .contains("stopped");
            let exit_code = event.exit_code.unwrap_or(if cancelled { 0 } else { -1 });
            let error = (!cancelled && exit_code != 0).then_some(event.termination_reason.as_str());
            if let Ok(done) = finish_agent_turn(
                &binding.store,
                &binding.chat_key,
                &binding.provider_id,
                Some(&session_id),
                exit_code,
                error,
                cancelled,
            ) {
                self.events.publish(
                    EventType::AgentSessionStatusChanged,
                    done.project_id.as_deref(),
                    Some(&session_id),
                    Some(&done.conversation_id),
                    None,
                    serde_json::json!({
                        "status": if done.error.is_some() { "failed" } else if cancelled { "cancelled" } else { "completed" }
                    }),
                );
            }
        }
    }
}

pub(crate) struct AgentTurnStarted {
    pub conversation_id: String,
    pub project_id: Option<String>,
    pub provider_id: String,
    pub provider_session_id: Option<String>,
    pub message: String,
}

pub(crate) struct AgentChatLine {
    pub chat_key: String,
    pub provider_id: String,
    pub line: String,
}

pub(crate) struct AgentChatTurnDone {
    pub chat_key: String,
    pub provider_id: String,
    pub conversation_id: String,
    pub project_id: Option<String>,
    pub exit_code: i32,
    pub session_id: Option<String>,
    pub error: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn begin_agent_turn(
    store: &WorkspaceStore,
    chat_key: &str,
    project_id: Option<&str>,
    working_directory: Option<&str>,
    agent_id: Option<&str>,
    provider_id: &str,
    model_id: Option<&str>,
    effort: Option<&str>,
    provider_session_id: Option<&str>,
    message: &str,
    skill_metadata: Option<&crate::skills::SkillTurnMetadata>,
) -> Result<AgentTurnStarted, String> {
    let conversation_id = agent_conversation_id(chat_key);
    let stored_message = redact(message);
    let project_id = project_id.map(str::to_string);
    let provider_session_id = provider_session_id.map(str::to_string);
    store
        .update(|workspace| {
            let now = now_millis();
            if let Some(conversation) = workspace
                .agent_conversations
                .iter_mut()
                .find(|conversation| conversation.id == conversation_id)
            {
                if conversation.title.is_none()
                    || conversation.title.as_deref() == Some("New coding thread")
                {
                    conversation.title = Some(agent_chat::conversation_title(&stored_message));
                }
                conversation.project_id = project_id.clone().or(conversation.project_id.clone());
                conversation.working_directory = working_directory
                    .map(str::to_string)
                    .or(conversation.working_directory.clone());
                conversation.agent_id = agent_id
                    .map(str::to_string)
                    .or(conversation.agent_id.clone());
                conversation.provider_id = provider_id.to_string();
                conversation.model_id = model_id
                    .map(str::to_string)
                    .or(conversation.model_id.clone());
                conversation.effort = effort.map(str::to_string).or(conversation.effort.clone());
                conversation.provider_session_id = provider_session_id
                    .clone()
                    .or(conversation.provider_session_id.clone());
                conversation.status = records::AgentConversationStatus::Running;
                conversation.last_error = None;
                conversation.updated_at = now;
            } else {
                workspace
                    .agent_conversations
                    .push(records::AgentConversationRecord {
                        id: conversation_id.clone(),
                        frontend_chat_key: chat_key.to_string(),
                        title: Some(agent_chat::conversation_title(&stored_message)),
                        project_id: project_id.clone(),
                        working_directory: working_directory.map(str::to_string),
                        agent_id: agent_id.map(str::to_string),
                        provider_id: provider_id.to_string(),
                        model_id: model_id.map(str::to_string),
                        effort: effort.map(str::to_string),
                        provider_session_id: provider_session_id.clone(),
                        status: records::AgentConversationStatus::Running,
                        last_error: None,
                        created_at: now,
                        updated_at: now,
                    });
            }
            workspace
                .agent_conversation_messages
                .push(records::AgentConversationMessage {
                    id: format!(
                        "acm_{}_{}",
                        now,
                        workspace.agent_conversation_messages.len()
                    ),
                    conversation_id: conversation_id.clone(),
                    role: records::AgentConversationMessageRole::User,
                    content: stored_message.clone(),
                    metadata: skill_metadata
                        .map(|metadata| serde_json::to_value(metadata).unwrap_or_default())
                        .unwrap_or_default(),
                    created_at: now,
                });
            Ok(())
        })
        .map_err(|_| "The conversation could not be saved.".to_string())?;
    Ok(AgentTurnStarted {
        conversation_id,
        project_id,
        provider_id: provider_id.to_string(),
        provider_session_id,
        message: stored_message,
    })
}

pub(crate) fn attach_agent_session(
    store: &WorkspaceStore,
    chat_key: &str,
    provider_session_id: &str,
) -> Result<(), String> {
    let conversation_id = agent_conversation_id(chat_key);
    store
        .update(|workspace| {
            let conversation = workspace
                .agent_conversations
                .iter_mut()
                .find(|conversation| conversation.id == conversation_id)
                .ok_or(RemoteError::ConversationNotFound)?;
            conversation.provider_session_id = Some(provider_session_id.to_string());
            conversation.updated_at = now_millis();
            Ok(())
        })
        .map_err(|_| "The conversation could not be linked to its Desktop session.".to_string())
}

pub(crate) fn mark_agent_turn_idle(store: &WorkspaceStore, chat_key: &str) -> Result<(), String> {
    let conversation_id = agent_conversation_id(chat_key);
    store
        .update(|workspace| {
            let conversation = workspace
                .agent_conversations
                .iter_mut()
                .find(|conversation| conversation.id == conversation_id)
                .ok_or(RemoteError::ConversationNotFound)?;
            if conversation.status == records::AgentConversationStatus::Running {
                conversation.status = records::AgentConversationStatus::Idle;
                conversation.updated_at = now_millis();
            }
            Ok(())
        })
        .map_err(|_| "The conversation could not be marked idle.".to_string())
}

pub(crate) fn record_agent_line(
    store: &WorkspaceStore,
    chat_key: &str,
    provider_session_id: Option<&str>,
    assistant_content: Option<&str>,
) -> Result<(), String> {
    let conversation_id = agent_conversation_id(chat_key);
    store
        .update(|workspace| {
            let updated_at = now_millis();
            let conversation = workspace
                .agent_conversations
                .iter_mut()
                .find(|conversation| conversation.id == conversation_id)
                .ok_or(RemoteError::ConversationNotFound)?;
            if let Some(session_id) = provider_session_id {
                conversation.provider_session_id = Some(session_id.to_string());
            }
            conversation.updated_at = updated_at;
            let should_append = assistant_content.is_some_and(|content| !content.trim().is_empty());
            if should_append {
                let content = assistant_content.expect("checked above");
                workspace
                    .agent_conversation_messages
                    .push(records::AgentConversationMessage {
                        id: format!(
                            "acm_{}_{}",
                            updated_at,
                            workspace.agent_conversation_messages.len()
                        ),
                        conversation_id,
                        role: records::AgentConversationMessageRole::Assistant,
                        content: redact(content),
                        metadata: serde_json::Value::Null,
                        created_at: updated_at,
                    });
            }
            Ok(())
        })
        .map_err(|_| "The conversation could not be updated.".to_string())
}

pub(crate) fn finish_agent_turn(
    store: &WorkspaceStore,
    chat_key: &str,
    provider_id: &str,
    provider_session_id: Option<&str>,
    exit_code: i32,
    error: Option<&str>,
    cancelled: bool,
) -> Result<AgentChatTurnDone, String> {
    let conversation_id = agent_conversation_id(chat_key);
    let result = store
        .update(|workspace| {
            let conversation = workspace
                .agent_conversations
                .iter_mut()
                .find(|conversation| conversation.id == conversation_id)
                .ok_or(RemoteError::ConversationNotFound)?;
            if let Some(session_id) = provider_session_id {
                conversation.provider_session_id = Some(session_id.to_string());
            }
            conversation.status = if cancelled {
                records::AgentConversationStatus::Cancelled
            } else if error.is_some() || exit_code != 0 {
                records::AgentConversationStatus::Failed
            } else {
                records::AgentConversationStatus::Completed
            };
            conversation.last_error = error.map(redact);
            conversation.updated_at = now_millis();
            Ok(AgentChatTurnDone {
                conversation_id: conversation_id.clone(),
                chat_key: chat_key.to_string(),
                provider_id: provider_id.to_string(),
                project_id: conversation.project_id.clone(),
                exit_code,
                session_id: conversation.provider_session_id.clone(),
                error: conversation.last_error.clone(),
            })
        })
        .map_err(|_| "The conversation could not be finalized.".to_string())?;
    Ok(result)
}

pub(crate) fn agent_conversation_id(chat_key: &str) -> String {
    format!("acv_{chat_key}")
}

fn runtime_session_summary(session: &session::RuntimeSessionRecord) -> RuntimeSessionSummary {
    RuntimeSessionSummary {
        id: session.id.clone(),
        project_id: session.project_id.clone(),
        task_id: session.task_id.clone(),
        agent_role: enum_name(session.agent_role),
        runtime_id: session.runtime_id.clone(),
        runtime_name: session.runtime_name.clone(),
        runtime_version: session.runtime_version.clone(),
        status: enum_name(session.status),
        started_at: session.started_at,
        completed_at: session.completed_at,
        exit_code: session.exit_code,
        termination_reason: session.termination_reason.clone(),
        parent_session_id: session.parent_session_id.clone(),
        agent_run_id: session.agent_run_id.clone(),
        workspace_configuration_id: session.workspace_configuration_id.clone(),
        terminal_configuration_id: session.terminal_configuration_id.clone(),
        transport: enum_name(session.transport),
    }
}

fn agent_run_summary(run: &records::AgentRunRecord) -> AgentRunSummary {
    AgentRunSummary {
        id: run.id.clone(),
        project_id: run.project_id.clone(),
        task_id: run.task_id.clone(),
        agent_role: enum_name(run.role),
        status: enum_name(run.status),
        provider: provider_info(&run.provider_id, Some(&run.model_id), None),
        started_at: run.started_at,
        completed_at: run.completed_at,
        duration_ms: run.duration_ms,
        parent_run_id: run.parent_run_id.clone(),
        workspace_configuration_id: run.workspace_configuration_id.clone(),
        terminal_configuration_id: run.terminal_configuration_id.clone(),
    }
}

pub(crate) fn conversation_dto(
    workspace: &records::Workspace,
    conversation: &records::AgentConversationRecord,
) -> Conversation {
    const MAX_MESSAGES: usize = 100;
    const MAX_TEXT_BYTES: usize = 160 * 1024;

    let mut stored_messages: Vec<_> = workspace
        .agent_conversation_messages
        .iter()
        .filter(|message| message.conversation_id == conversation.id)
        .collect();
    stored_messages.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.id.cmp(&right.id))
    });

    // Work backwards so the phone always receives the newest coherent window.
    // Individual records are bounded too, but without an aggregate budget a
    // valid long conversation could exceed the relay's 256 KiB envelope.
    let mut remaining_text_bytes = MAX_TEXT_BYTES;
    let mut messages = Vec::new();
    for message in stored_messages.iter().rev().take(MAX_MESSAGES) {
        let content = remote_text(&message.content, 64 * 1024);
        let content_bytes = content.len();
        if content_bytes > remaining_text_bytes {
            break;
        }
        remaining_text_bytes -= content_bytes;
        messages.push(ConversationMessage {
            id: bounded_text(&message.id, 160),
            conversation_id: bounded_text(&message.conversation_id, 160),
            role: match message.role {
                records::AgentConversationMessageRole::User => ConversationMessageRole::User,
                records::AgentConversationMessageRole::Assistant => {
                    ConversationMessageRole::Assistant
                }
                records::AgentConversationMessageRole::System => ConversationMessageRole::System,
            },
            content,
            // Skill metadata is not rendered remotely. Do not spend the wire
            // budget on an open-ended legacy JSON value.
            metadata: serde_json::Value::Null,
            created_at: message.created_at,
        });
    }
    let history_truncated = messages.len() < stored_messages.len();
    messages.reverse();
    Conversation {
        id: bounded_text(&conversation.id, 160),
        project_id: conversation.project_id.clone(),
        agent_id: conversation.agent_id.clone(),
        working_directory: conversation.working_directory.clone(),
        provider: provider_info(
            &conversation.provider_id,
            conversation.model_id.as_deref(),
            conversation.effort.as_deref(),
        ),
        provider_session_id: conversation.provider_session_id.clone(),
        status: enum_name(conversation.status),
        last_error: conversation
            .last_error
            .as_deref()
            .map(|error| remote_text(error, 4_000)),
        messages,
        history_truncated,
        created_at: conversation.created_at,
        updated_at: conversation.updated_at,
    }
}

fn agent_provider_status(provider_id: &str) -> String {
    if crate::agents::manifest(provider_id).is_none()
        && !crate::runtime::is_discovered_runtime_id(provider_id)
    {
        return "unsupported".into();
    }
    crate::runtime::detect_one(provider_id)
        .map(|detection| enum_name(detection.readiness))
        .unwrap_or_else(|| "unavailable".into())
}

fn provider_info(
    provider_id: &str,
    model_id: Option<&str>,
    effort: Option<&str>,
) -> AgentProviderInfo {
    AgentProviderInfo {
        id: provider_id.to_string(),
        display_name: crate::agents::manifest(provider_id)
            .map(|manifest| manifest.display_name.to_string())
            .unwrap_or_else(|| provider_id.to_string()),
        model_id: model_id
            .filter(|model| !model.is_empty())
            .map(str::to_string),
        effort: effort
            .filter(|effort| !effort.is_empty())
            .map(str::to_string),
    }
}

fn enum_name<T: serde::Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

fn map_agent_start_error(error: &str) -> RemoteError {
    if error.contains("already has a turn") {
        RemoteError::SessionUnavailable
    } else if error.contains("provider") || error.contains("native Agent chat") {
        RemoteError::ProviderUnavailable
    } else {
        RemoteError::Internal
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manager::{BudgetPreference, ManagerRequest, ManagerRequestStatus};
    use crate::records::{AgentRole, AgentRunRecord, RunStatus, Workspace};
    use crate::testutil::TempDir;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    fn profile_fixture() -> records::AgentProfileRecord {
        records::AgentProfileRecord {
            id: "agent_1".into(),
            name: "Research".into(),
            persona_id: None,
            provider_id: "missing-provider".into(),
            model_id: None,
            effort: None,
            brief: Some("private instructions".into()),
            computer_use: false,
            created_at: 1,
            updated_at: 2,
        }
    }

    #[test]
    fn remote_agent_profiles_validate_and_never_export_instructions() {
        let (_dir, api) = api();
        let profile = profile_fixture();
        assert!(agent_chat::validate_agent_profiles(std::slice::from_ref(&profile)).is_ok());
        let mut invalid = profile.clone();
        invalid.id = "../unsafe".into();
        assert!(agent_chat::validate_agent_profiles(&[invalid]).is_err());
        let mut invalid = profile.clone();
        invalid.brief = Some("a".repeat(32 * 1024 + 1));
        assert!(agent_chat::validate_agent_profiles(&[invalid]).is_err());
        assert!(agent_chat::validate_agent_profiles(&[profile.clone(), profile.clone()]).is_err());
        assert!(agent_chat::validate_agent_profiles(&vec![profile.clone(); 129]).is_err());
        api.store
            .update(|workspace| {
                workspace.agent_profiles = vec![profile];
                Ok(())
            })
            .unwrap();
        let profiles = block_on(api.list_agents()).unwrap();
        assert_eq!(profiles[0].provider_status, "unsupported");
        api.store
            .update(|workspace| {
                workspace.agent_profiles[0].provider_id = crate::agents::AGENT_CLAUDE_CODE.into();
                Ok(())
            })
            .unwrap();
        let claude = block_on(api.list_agents()).unwrap();
        assert_ne!(claude[0].provider_status, "unsupported");
        api.store
            .update(|workspace| {
                workspace.agent_profiles[0].provider_id = "missing-provider".into();
                Ok(())
            })
            .unwrap();
        assert!(!serde_json::to_string(&profiles)
            .unwrap()
            .contains("private instructions"));
        assert_eq!(
            block_on(api.start_agent_conversation("missing", "hello")).unwrap_err(),
            RemoteError::NotFound
        );
        assert_eq!(
            block_on(api.start_agent_conversation("agent_1", "hello")).unwrap_err(),
            RemoteError::SessionUnavailable
        );
        assert_eq!(
            block_on(api.start_agent_conversation("agent_1", "")).unwrap_err(),
            RemoteError::InvalidRequest
        );
    }

    #[test]
    fn remote_agent_profiles_bound_legacy_records_and_conversation_summaries() {
        let (_dir, api) = api();
        api.store
            .update(|workspace| {
                workspace.agent_profiles = (0..140)
                    .map(|index| records::AgentProfileRecord {
                        id: format!("agent_{index}"),
                        ..profile_fixture()
                    })
                    .collect();
                workspace.agent_conversations = (0..110)
                    .map(|index| records::AgentConversationRecord {
                        id: format!("conversation_{index}"),
                        frontend_chat_key: format!("chat_{index}"),
                        title: None,
                        project_id: None,
                        working_directory: None,
                        agent_id: Some("agent_0".into()),
                        provider_id: "missing-provider".into(),
                        model_id: None,
                        effort: None,
                        provider_session_id: None,
                        status: records::AgentConversationStatus::Completed,
                        last_error: None,
                        created_at: index,
                        updated_at: index,
                    })
                    .collect();
                Ok(())
            })
            .unwrap();
        let profiles = block_on(api.list_agents()).unwrap();
        assert_eq!(profiles.len(), 128);
        assert_eq!(profiles[0].conversations.len(), 100);
        assert_eq!(profiles[0].conversations[0].id, "conversation_109");
        assert!(serde_json::to_vec(&profiles).unwrap().len() < MAX_REMOTE_PAYLOAD_TEXT_BYTES);
    }

    #[test]
    fn remote_conversation_history_has_an_aggregate_wire_budget() {
        let conversation = records::AgentConversationRecord {
            id: "acv_mobile_test".into(),
            frontend_chat_key: "mobile_test".into(),
            title: Some("Mobile test".into()),
            project_id: None,
            working_directory: None,
            agent_id: Some("agent_1".into()),
            provider_id: crate::agents::AGENT_CODEX_CLI.into(),
            model_id: None,
            effort: None,
            provider_session_id: None,
            status: records::AgentConversationStatus::Completed,
            last_error: None,
            created_at: 1,
            updated_at: 200,
        };
        let mut workspace = Workspace::default();
        workspace.agent_conversation_messages = (0..150)
            .map(|index| records::AgentConversationMessage {
                id: format!("message_{index}"),
                conversation_id: conversation.id.clone(),
                role: records::AgentConversationMessageRole::Assistant,
                content: "x".repeat(8 * 1024),
                metadata: serde_json::json!({ "legacy": "y".repeat(16 * 1024) }),
                created_at: index,
            })
            .collect();

        let remote = conversation_dto(&workspace, &conversation);
        assert!(remote.history_truncated);
        assert!(!remote.messages.is_empty());
        assert!(remote.messages.len() <= 100);
        assert!(remote
            .messages
            .iter()
            .all(|message| message.metadata.is_null()));
        assert_eq!(remote.messages.last().unwrap().id, "message_149");
        assert!(
            serde_json::to_vec(&remote).unwrap().len() < crate::remote::protocol::MAX_MESSAGE_BYTES
        );
    }

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        fn no_op(_: *const ()) {}
        fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, no_op, no_op, no_op);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut context = Context::from_waker(&waker);
        let mut future = Box::pin(future);
        match Future::poll(Pin::as_mut(&mut future), &mut context) {
            Poll::Ready(value) => value,
            Poll::Pending => panic!("remote facade future unexpectedly pending"),
        }
    }

    fn api() -> (TempDir, RemoteApi) {
        let dir = TempDir::new("remote");
        let api = RemoteApi::new(
            dir.path().to_path_buf(),
            Arc::new(SessionManager::default()),
            Arc::new(EventHub::default()),
        );
        (dir, api)
    }

    #[test]
    fn list_projects_reads_desktop_project_records() {
        let (_dir, api) = api();
        let mut workspace = Workspace::default();
        workspace.projects.push(records::ProjectRecord {
            id: "prj_one".into(),
            canonical_path: "/private/one".into(),
            name: "One".into(),
            created_at: 1,
            last_opened_at: 2,
            languages: vec!["Rust".into()],
            frameworks: Vec::new(),
            is_git_repository: true,
            last_detection_at: 2,
            detection_warnings: Vec::new(),
            folder_accessible: true,
        });
        api.store.save_for_test(&workspace);
        let projects = block_on(api.list_projects()).unwrap();
        assert_eq!(projects[0].id, "prj_one");
        let json = serde_json::to_string(&projects).unwrap();
        assert!(!json.contains("canonical_path"));
    }

    #[test]
    fn list_workspaces_returns_grid_metadata_without_absolute_paths() {
        let (dir, api) = api();
        let project_root = dir.path().join("project");
        let mut workspace = Workspace::default();
        workspace.projects.push(records::ProjectRecord {
            id: "prj_one".into(),
            canonical_path: project_root.to_string_lossy().into_owned(),
            name: "One".into(),
            created_at: 1,
            last_opened_at: 2,
            languages: vec!["Rust".into()],
            frameworks: Vec::new(),
            is_git_repository: true,
            last_detection_at: 2,
            detection_warnings: Vec::new(),
            folder_accessible: true,
        });
        workspace
            .workspace_configurations
            .push(crate::workspaces::WorkspaceConfiguration {
                id: "ws_one".into(),
                project_id: "prj_one".into(),
                name: "My terminal grid".into(),
                created_at: 1,
                updated_at: 3,
                last_opened_at: 4,
                product_mode: crate::workspaces::ProductMode::ProofSpace,
                layout: crate::workspaces::WorkspaceLayoutConfiguration {
                    preset_id: "split-2".into(),
                    rows: 1,
                    columns: 2,
                    terminal_count: 2,
                    custom: false,
                    pane_sizes: vec![0.5, 0.5],
                },
                terminals: vec![
                    crate::workspaces::TerminalConfiguration {
                        id: "term_one".into(),
                        pane_id: "pane_one".into(),
                        position: 0,
                        runtime_id: Some("codex-cli".into()),
                        role: Some("builder".into()),
                        display_name: "Builder".into(),
                        auto_start: false,
                        working_dir: Some(project_root.join("src").to_string_lossy().into_owned()),
                        created_at: 1,
                    },
                    crate::workspaces::TerminalConfiguration {
                        id: "term_two".into(),
                        pane_id: "pane_two".into(),
                        position: 1,
                        runtime_id: None,
                        role: None,
                        display_name: "Unassigned".into(),
                        auto_start: false,
                        working_dir: None,
                        created_at: 1,
                    },
                ],
                setup_version: crate::workspaces::SETUP_VERSION,
                concurrency: crate::workspaces::WorkspaceConcurrencyPolicy {
                    maximum_concurrent_sessions: 1,
                    auto_start_assigned_terminals: false,
                    startup_mode: crate::workspaces::StartupMode::Manual,
                    startup_delay_ms: 0,
                    stop_all_on_workspace_close: false,
                    isolation_mode: crate::workspaces::IsolationMode::SharedProjectFolder,
                },
            });
        api.store.save_for_test(&workspace);

        let workspaces = block_on(api.list_workspaces()).unwrap();
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].name, "My terminal grid");
        assert_eq!(workspaces[0].layout.terminal_count, 2);
        assert_eq!(
            workspaces[0].terminals[0].working_dir.as_deref(),
            Some("src")
        );
        assert_eq!(workspaces[0].terminals[1].runtime_id, None);
        let encoded = serde_json::to_string(&workspaces).unwrap();
        assert!(!encoded.contains(project_root.to_string_lossy().as_ref()));
    }

    #[test]
    fn working_directory_labels_are_project_relative_or_hidden() {
        let root = Path::new("/private/project");
        assert_eq!(
            safe_relative_working_dir(root, Some("/private/project/src")),
            Some("src".into())
        );
        assert_eq!(
            safe_relative_working_dir(root, Some("/private/project")),
            None
        );
        assert_eq!(
            safe_relative_working_dir(root, Some("/private/project/../secret")),
            None
        );
        assert_eq!(
            safe_relative_working_dir(root, Some("/private/other")),
            None
        );
        assert_eq!(safe_relative_working_dir(root, None), None);
    }

    #[test]
    fn code_threads_resolve_and_persist_only_project_relative_folders() {
        let (dir, api) = api();
        let project_root = dir.path().join("proofstack");
        std::fs::create_dir_all(project_root.join("src")).unwrap();
        let mut workspace = Workspace::default();
        workspace.projects.push(records::ProjectRecord {
            id: "prj_code".into(),
            canonical_path: project_root.to_string_lossy().into_owned(),
            name: "FlagForge AI".into(),
            created_at: 1,
            last_opened_at: 1,
            languages: vec!["Rust".into()],
            frameworks: Vec::new(),
            is_git_repository: true,
            last_detection_at: 1,
            detection_warnings: Vec::new(),
            folder_accessible: true,
        });
        api.store.save_for_test(&workspace);

        let (resolved, label) = api
            .resolve_project_working_directory("prj_code", "src")
            .unwrap();
        assert_eq!(resolved, project_root.join("src").canonicalize().unwrap());
        assert_eq!(label.as_deref(), Some("src"));
        assert_eq!(
            api.resolve_project_working_directory("prj_code", "../outside")
                .unwrap_err(),
            RemoteError::NotFound
        );

        begin_agent_turn(
            &api.store,
            "code_thread",
            Some("prj_code"),
            Some("src"),
            None,
            crate::agents::AGENT_CODEX_CLI,
            None,
            None,
            None,
            "inspect this folder",
            None,
        )
        .unwrap();
        let conversation = api
            .store
            .load()
            .unwrap()
            .agent_conversations
            .into_iter()
            .find(|conversation| conversation.id == "acv_code_thread")
            .unwrap();
        assert_eq!(conversation.working_directory.as_deref(), Some("src"));
        assert!(!serde_json::to_string(&conversation)
            .unwrap()
            .contains(project_root.to_string_lossy().as_ref()));
    }

    #[test]
    fn attention_feed_exposes_bounded_review_state_without_request_body() {
        let (_dir, api) = api();
        let mut workspace = Workspace::default();
        workspace.manager_requests.push(ManagerRequest {
            id: "req_one".into(),
            workspace_configuration_id: "ws_one".into(),
            project_id: "prj_one".into(),
            user_request: "do not expose this private request body".into(),
            created_at: 1,
            updated_at: 2,
            status: ManagerRequestStatus::Proposed,
            constraints: Default::default(),
            maximum_agents: None,
            user_budget_preference: BudgetPreference::Balanced,
            shared_folder_acknowledged: false,
            approved_at: None,
        });
        api.store.save_for_test(&workspace);

        let items = block_on(api.list_attention()).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].kind, "manager-approval");
        let encoded = serde_json::to_string(&items).unwrap();
        assert!(!encoded.contains("private request body"));
        assert!(!encoded.contains("/Users/"));
    }

    #[test]
    fn project_sessions_filter_persisted_runs_by_project() {
        let (_dir, api) = api();
        let mut workspace = Workspace::default();
        for (id, project_id) in [("prj_one", "prj_one"), ("prj_two", "prj_two")] {
            workspace.projects.push(records::ProjectRecord {
                id: id.into(),
                canonical_path: format!("/private/{id}"),
                name: id.into(),
                created_at: 1,
                last_opened_at: 1,
                languages: Vec::new(),
                frameworks: Vec::new(),
                is_git_repository: false,
                last_detection_at: 0,
                detection_warnings: Vec::new(),
                folder_accessible: true,
            });
            workspace.agent_runs.push(AgentRunRecord {
                id: format!("run_{id}"),
                project_id: project_id.into(),
                task_id: "task_1".into(),
                role: AgentRole::Builder,
                status: RunStatus::Completed,
                selected_model_tier: None,
                provider_id: "codex-cli".into(),
                model_id: "model".into(),
                started_at: 1,
                completed_at: Some(2),
                duration_ms: Some(1),
                estimated_cost_usd: 0.0,
                parent_run_id: None,
                error_summary: None,
                workspace_configuration_id: None,
                terminal_configuration_id: None,
            });
        }
        api.store.save_for_test(&workspace);
        let sessions = block_on(api.list_project_sessions("prj_one")).unwrap();
        assert_eq!(sessions.agent_runs.len(), 1);
        assert_eq!(sessions.agent_runs[0].project_id, "prj_one");
    }

    #[test]
    fn conversation_and_provider_continuation_reload() {
        let (dir, api) = api();
        let started = begin_agent_turn(
            &api.store,
            "chat_frontend",
            Some("prj_one"),
            None,
            Some("agent_one"),
            "codex-cli",
            Some("model"),
            Some("high"),
            None,
            "hello token=secret-value",
            None,
        )
        .unwrap();
        record_agent_line(
            &api.store,
            "chat_frontend",
            Some("thread_123"),
            Some("hello back"),
        )
        .unwrap();
        finish_agent_turn(
            &api.store,
            "chat_frontend",
            "codex-cli",
            Some("thread_123"),
            0,
            None,
            false,
        )
        .unwrap();

        let reloaded = RemoteApi::new(
            dir.path().to_path_buf(),
            Arc::new(SessionManager::default()),
            Arc::new(EventHub::default()),
        );
        let history = block_on(
            reloaded.get_session_history(SessionTarget::AgentConversation(started.conversation_id)),
        )
        .unwrap();
        assert_eq!(history.messages.len(), 2);
        assert_eq!(history.messages[0].role, ConversationMessageRole::User);
        assert_eq!(history.messages[1].role, ConversationMessageRole::Assistant);
        assert_eq!(history.provider_session_id.as_deref(), Some("thread_123"));
        assert!(!history.messages[0].content.contains("secret-value"));
    }

    #[test]
    fn agent_conversation_stop_requires_an_existing_running_record() {
        let (_dir, api) = api();
        assert_eq!(
            api.stop_agent_conversation("acv_missing").unwrap_err(),
            RemoteError::ConversationNotFound
        );

        let mut workspace = Workspace::default();
        workspace
            .agent_conversations
            .push(records::AgentConversationRecord {
                id: "acv_finished".into(),
                frontend_chat_key: "chat_finished".into(),
                title: None,
                project_id: None,
                working_directory: None,
                agent_id: None,
                provider_id: "codex-cli".into(),
                model_id: None,
                effort: None,
                provider_session_id: None,
                status: records::AgentConversationStatus::Completed,
                last_error: None,
                created_at: 1,
                updated_at: 2,
            });
        workspace
            .agent_conversations
            .push(records::AgentConversationRecord {
                id: "acv_running".into(),
                frontend_chat_key: "chat_running".into(),
                title: None,
                project_id: None,
                working_directory: None,
                agent_id: None,
                provider_id: "codex-cli".into(),
                model_id: None,
                effort: None,
                provider_session_id: None,
                status: records::AgentConversationStatus::Running,
                last_error: None,
                created_at: 1,
                updated_at: 2,
            });
        workspace
            .agent_conversations
            .push(records::AgentConversationRecord {
                id: "acv_bad_key".into(),
                frontend_chat_key: "bad key".into(),
                title: None,
                project_id: None,
                working_directory: None,
                agent_id: None,
                provider_id: "codex-cli".into(),
                model_id: None,
                effort: None,
                provider_session_id: None,
                status: records::AgentConversationStatus::Running,
                last_error: None,
                created_at: 1,
                updated_at: 2,
            });
        api.store.save_for_test(&workspace);

        assert_eq!(
            api.stop_agent_conversation("").unwrap_err(),
            RemoteError::InvalidRequest
        );
        assert_eq!(
            api.stop_agent_conversation("acv_finished").unwrap_err(),
            RemoteError::SessionUnavailable
        );
        assert_eq!(
            api.stop_agent_conversation("acv_bad_key").unwrap_err(),
            RemoteError::Internal
        );
        api.stop_agent_conversation("acv_running").unwrap();
    }

    #[test]
    fn facade_reads_agent_runs_without_tauri_command_dispatch() {
        let (_dir, api) = api();
        let mut workspace = Workspace::default();
        workspace.agent_runs.push(AgentRunRecord {
            id: "run_only".into(),
            project_id: "prj_one".into(),
            task_id: "task_1".into(),
            role: AgentRole::Builder,
            status: RunStatus::Running,
            selected_model_tier: None,
            provider_id: "codex-cli".into(),
            model_id: "model".into(),
            started_at: 1,
            completed_at: None,
            duration_ms: None,
            estimated_cost_usd: 0.0,
            parent_run_id: None,
            error_summary: None,
            workspace_configuration_id: None,
            terminal_configuration_id: None,
        });
        api.store.save_for_test(&workspace);
        let detail = block_on(api.get_session(SessionTarget::AgentRun("run_only".into()))).unwrap();
        assert!(matches!(detail, SessionDetail::AgentRun { .. }));
    }

    #[test]
    fn automation_remote_dto_omits_host_paths_and_bounds_timeline() {
        assert_eq!(
            remote_text("Use /skills:audit first", 200),
            "Use /skills:audit first"
        );
        assert_eq!(
            remote_text("Read /tmp/private/report.txt", 200),
            "Read <hidden path>"
        );
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/tester".into());
        let mut timeline = Vec::new();
        for index in 0..(MAX_REMOTE_AUTOMATION_TIMELINE + 5) {
            timeline.push(crate::automations::AutomationTimelineEvent {
                at: index as u64,
                kind: "worktree".into(),
                message: format!("Prepared {home}/Projects/private-{index}"),
                detail: Some(format!("{home}/.proofstack/wt/{index}")),
            });
        }
        let run = crate::automations::AutomationRunRecord {
            id: "arun_one".into(),
            automation_id: "auto_one".into(),
            project_id: "prj_one".into(),
            trigger: "manual".into(),
            status: crate::automations::AutomationRunStatus::Running,
            attempt: 1,
            max_attempts: 2,
            started_at: 1,
            finished_at: None,
            worktree_path: format!("{home}/.proofstack/wt/arun_one"),
            branch: "proofstack/automation/arun_one".into(),
            base_commit: "abcdef".into(),
            session_id: Some("ses_one".into()),
            gate: None,
            files_changed: None,
            failure_reason: None,
            agent_summary: None,
            cost_usd: None,
            snapshot_commit: None,
            merge_commit: None,
            timeline,
        };

        let dto = automation_run_dto(&run);
        assert!(dto.timeline_truncated);
        assert_eq!(dto.timeline.len(), MAX_REMOTE_AUTOMATION_TIMELINE);
        let encoded = serde_json::to_string(&dto).unwrap();
        assert!(!encoded.contains(&home));
        assert!(!encoded.contains("worktreePath"));
        assert!(!encoded.contains("sessionId"));
        assert!(!encoded.contains("detail"));
    }

    #[test]
    fn automation_proof_and_plugin_state_hide_evidence_and_credentials() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users/tester".into());
        let proof = crate::automations::AutomationProof {
            run_id: "arun_one".into(),
            automation_name: "Review".into(),
            status: crate::automations::AutomationRunStatus::AwaitingApproval,
            verdict: "Verification passed.".into(),
            attempts: 1,
            max_attempts: 2,
            duration_ms: Some(10),
            started_at: 1,
            trigger: "manual".into(),
            checks: vec![crate::automations::ProofCheck {
                name: "test".into(),
                command: format!("cat {home}/secret"),
                status: "passed".into(),
                summary: "passed".into(),
                duration_ms: 2,
                output_tail: "Authorization: Bearer abc123def456ghi789".into(),
                evidence_path: format!("{home}/evidence.log"),
            }],
            files: vec![crate::automations::ProofFile {
                path: "src/main.rs".into(),
                additions: 1,
                deletions: 0,
            }],
            files_changed: 1,
            agent_summary: None,
            cost_usd: None,
            base_commit: "abcdef".into(),
            branch: "feature".into(),
            timeline: Vec::new(),
        };
        let proof_json = serde_json::to_string(&automation_proof_dto(proof)).unwrap();
        assert!(!proof_json.contains(&home));
        assert!(!proof_json.contains("evidencePath"));
        assert!(!proof_json.contains("outputTail"));
        assert!(!proof_json.contains("command"));

        let plugin_json =
            serde_json::to_string(&plugins_state_dto(crate::plugins::view())).unwrap();
        assert!(!plugin_json.contains("lastFourCharacters"));
        assert!(!plugin_json.contains("transport"));
        assert!(!plugin_json.contains("headerName"));
        assert!(!plugin_json.contains("keyUrl"));
    }

    #[test]
    fn codex_model_catalog_uses_only_visible_bounded_live_entries() {
        let catalog = r#"{
            "models": [
                {
                    "slug": "gpt-6-astra",
                    "display_name": "GPT-6-Astra",
                    "description": "Current model",
                    "visibility": "list",
                    "default_reasoning_level": "low",
                    "supported_reasoning_levels": [
                        {"effort":"low","description":"Fast"},
                        {"effort":"ultra","description":"Deep"}
                    ]
                },
                {
                    "slug": "hidden-model",
                    "display_name": "Hidden",
                    "description": "Not for picker",
                    "visibility": "hide",
                    "default_reasoning_level": "medium",
                    "supported_reasoning_levels": [
                        {"effort":"medium","description":"Medium"}
                    ]
                }
            ]
        }"#;
        let models = parse_codex_model_catalog(catalog).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-6-astra");
        assert_eq!(models[0].default_reasoning_effort, "low");
        assert_eq!(models[0].supported_reasoning_efforts.len(), 2);
    }

    #[test]
    fn codex_model_catalog_accepts_current_large_vendor_payloads() {
        // Current Codex catalogs include large instruction/template fields that
        // FlagForge AI intentionally ignores. The real 0.155.1 output is already
        // larger than 256 KiB, so keep a regression fixture above that old cap.
        let ignored = "x".repeat(360 * 1024);
        let catalog = serde_json::json!({
            "models": [{
                "slug": "gpt-5.6-luna",
                "display_name": "GPT-5.6 Luna",
                "description": "Fast model",
                "visibility": "list",
                "default_reasoning_level": "low",
                "supported_reasoning_levels": [
                    {"effort":"low","description":"Fast"},
                    {"effort":"xhigh","description":"Deep"}
                ],
                "model_messages": {"persistent_instructions": ignored}
            }]
        })
        .to_string();

        assert!(catalog.len() > 256 * 1024);
        assert!(catalog.len() < MAX_CODEX_MODEL_CATALOG_BYTES);
        let models = parse_codex_model_catalog(&catalog).unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-5.6-luna");
        assert_eq!(models[0].supported_reasoning_efforts.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn codex_catalog_process_drains_output_larger_than_an_os_pipe_buffer() {
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                "i=0; while [ $i -lt 6000 ]; do printf '1234567890123456789012345678901234567890123456789012345678901234'; i=$((i+1)); done",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = command.spawn().unwrap();

        let output = collect_bounded_child_output(
            child,
            Duration::from_secs(3),
            MAX_CODEX_MODEL_CATALOG_BYTES,
            64 * 1024,
        )
        .unwrap();

        assert!(output.status.success());
        assert!(output.stdout.len() > 256 * 1024);
        assert!(!output.stdout_overflowed);
    }

    #[test]
    fn codex_current_model_is_read_from_terminal_status_not_a_static_default() {
        let models = parse_codex_model_catalog(
            r#"{"models":[
                {"slug":"gpt-6-astra","display_name":"Astra","description":"A","visibility":"list","default_reasoning_level":"low","supported_reasoning_levels":[{"effort":"low","description":"L"}]},
                {"slug":"gpt-5.6-sol","display_name":"Sol","description":"S","visibility":"list","default_reasoning_level":"low","supported_reasoning_levels":[{"effort":"low","description":"L"},{"effort":"high","description":"H"}]}
            ]}"#,
        )
        .unwrap();
        let output = "\x1b[2m gpt-6-astra low · /repo\x1b[0m\n\x1b[2m• \x1b[22mModel changed to gpt-5.6-sol high\x1b[0m";
        assert_eq!(
            current_codex_model(output, &models),
            (Some("gpt-5.6-sol".into()), Some("high".into()))
        );
    }

    #[test]
    fn codex_picker_current_row_is_resolved_only_against_catalog_models() {
        let models = parse_codex_model_catalog(
            r#"{"models":[
                {"slug":"gpt-6-astra","display_name":"Astra","description":"A","visibility":"list","default_reasoning_level":"low","supported_reasoning_levels":[{"effort":"low","description":"L"}]},
                {"slug":"gpt-5.6-sol","display_name":"Sol","description":"S","visibility":"list","default_reasoning_level":"low","supported_reasoning_levels":[{"effort":"low","description":"L"}]}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            picker_current_model(
                "Select Model and Effort\n  1. gpt-6-astra\n› 2. gpt-5.6-sol (current)",
                &models,
            ),
            Some(1)
        );
    }

    #[test]
    fn codex_effort_selection_preserves_supported_current_or_uses_default() {
        let model = RemoteRuntimeModel {
            id: "gpt-6-astra".into(),
            display_name: "Astra".into(),
            description: "A".into(),
            default_reasoning_effort: "low".into(),
            supported_reasoning_efforts: vec![
                RemoteRuntimeModelEffort {
                    effort: "low".into(),
                    description: "L".into(),
                },
                RemoteRuntimeModelEffort {
                    effort: "high".into(),
                    description: "H".into(),
                },
            ],
        };
        assert_eq!(
            target_reasoning_effort(&model, Some("high"), None).unwrap(),
            "high"
        );
        assert_eq!(
            target_reasoning_effort(&model, Some("medium"), None).unwrap(),
            "low"
        );
        assert_eq!(
            target_reasoning_effort(&model, Some("low"), Some("high")).unwrap(),
            "high"
        );
        assert_eq!(
            target_reasoning_effort(&model, Some("low"), Some("ultra")).unwrap_err(),
            RemoteError::InvalidRequest
        );
    }

    #[test]
    fn codex_reasoning_picker_routes_advanced_efforts_through_more_reasoning() {
        assert_eq!(picker_highlighted_index("› 1. Low (default)"), Some(0));
        assert_eq!(
            picker_highlighted_index("  1. Max\n› 2. Ultra (current)"),
            Some(1)
        );
        assert_eq!(reasoning_picker_route(0), (0, None));
        assert_eq!(reasoning_picker_route(3), (3, None));
        assert_eq!(reasoning_picker_route(4), (4, Some(0)));
        assert_eq!(reasoning_picker_route(5), (4, Some(1)));
    }

    #[test]
    fn claude_code_chat_uses_json_stream_input_and_never_plain_text_submission() {
        let lines = String::from_utf8(claude_stream_input("edit the app", true))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["type"], "control_request");
        assert_eq!(lines[0]["request"]["subtype"], "initialize");
        assert_eq!(lines[1]["type"], "user");
        assert_eq!(lines[1]["message"]["content"][0]["text"], "edit the app");
    }
}
