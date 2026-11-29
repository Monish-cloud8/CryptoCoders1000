//! Transport-safe FlagForge AI shapes.
//!
//! These DTOs deliberately do not mirror internal records wholesale. In
//! particular, runtime executable and working-directory paths never cross this
//! boundary, and frontend `chatKey` values remain distinct from conversation
//! ids.

use crate::records;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Component, Path};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub created_at: u64,
    pub last_opened_at: u64,
    pub languages: Vec<String>,
    pub frameworks: Vec<String>,
    pub is_git_repository: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGitChangedFile {
    pub path: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGitStatus {
    pub is_repository: bool,
    pub current_branch: Option<String>,
    pub head_commit_short: Option<String>,
    pub has_uncommitted_changes: bool,
    pub staged_file_count: usize,
    pub modified_file_count: usize,
    pub untracked_file_count: usize,
    pub conflicted_file_count: usize,
    pub changed_files_preview: Vec<RemoteGitChangedFile>,
    pub repository_warnings: Vec<String>,
    pub recent_commits: Vec<RemoteGitCommit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGitCommit {
    pub short_id: String,
    pub summary: String,
    pub committed_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGitDiffFile {
    pub path: String,
    pub status: String,
    pub binary: bool,
    pub patch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGitDiff {
    pub files: Vec<RemoteGitDiffFile>,
    pub truncated: bool,
}

/// The outcome of one remote git action (commit, push, checkout, branch).
/// `ok: false` carries git's own message so the phone can show why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteGitActionResult {
    pub ok: bool,
    pub action: String,
    pub output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProviderStatus {
    pub id: String,
    pub display_name: String,
    pub status: String,
}

/// Remote automation state is intentionally not the persisted run record.
/// Worktree/evidence paths and full gate records stay on Desktop.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationRecord {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub prompt: String,
    pub prompt_truncated: bool,
    pub runtime_id: String,
    pub skill_id: Option<String>,
    pub skill_digest: Option<String>,
    pub precheck: Option<String>,
    pub precheck_timeout_ms: u64,
    pub schedule: Option<RemoteAutomationSchedule>,
    pub grace_ms: u64,
    pub session_mode: String,
    pub max_retries: u8,
    pub max_runtime_ms: u64,
    pub max_changed_files: Option<u32>,
    pub permissions: RemoteAutomationPermissions,
    pub enabled: bool,
    pub created_at: u64,
    pub updated_at: u64,
    pub last_run_at: Option<u64>,
    pub next_run_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationSchedule {
    pub days: Vec<u8>,
    pub hour: u8,
    pub minute: u8,
    pub interval_minutes: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationPermissions {
    pub modify_files: bool,
    pub run_gate_commands: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationTimelineEvent {
    pub at: u64,
    pub kind: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationRun {
    pub id: String,
    pub automation_id: String,
    pub project_id: String,
    pub trigger: String,
    pub status: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub branch: String,
    pub base_commit: String,
    pub files_changed: Option<u32>,
    pub failure_reason: Option<String>,
    pub agent_summary: Option<String>,
    pub cost_usd: Option<f64>,
    pub snapshot_commit: Option<String>,
    pub merge_commit: Option<String>,
    pub timeline: Vec<RemoteAutomationTimelineEvent>,
    pub timeline_truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationsState {
    pub automations: Vec<RemoteAutomationRecord>,
    pub runs: Vec<RemoteAutomationRun>,
    pub stats: BTreeMap<String, RemoteAutomationStats>,
    pub automations_truncated: bool,
    pub runs_truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationStats {
    pub total_runs: u32,
    pub passed_runs: u32,
    pub failed_runs: u32,
    pub average_duration_ms: Option<u64>,
    pub last_success_at: Option<u64>,
    pub last_failure_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationProofCheck {
    pub name: String,
    pub status: String,
    pub summary: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationProofFile {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAutomationProof {
    pub run_id: String,
    pub automation_name: String,
    pub status: String,
    pub verdict: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub duration_ms: Option<u64>,
    pub started_at: u64,
    pub trigger: String,
    pub checks: Vec<RemoteAutomationProofCheck>,
    pub checks_truncated: bool,
    pub files: Vec<RemoteAutomationProofFile>,
    pub files_truncated: bool,
    pub files_changed: u32,
    pub agent_summary: Option<String>,
    pub cost_usd: Option<f64>,
    pub base_commit: String,
    pub branch: String,
    pub timeline: Vec<RemoteAutomationTimelineEvent>,
    pub timeline_truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTokenActivityRecord {
    pub provider_id: String,
    pub tokens: u64,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTokenActivityProvider {
    pub provider_id: String,
    pub display_name: String,
    pub icon_key: String,
    pub data_available: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteTokenActivitySnapshot {
    pub scanned_at: i64,
    pub records: Vec<RemoteTokenActivityRecord>,
    pub providers: Vec<RemoteTokenActivityProvider>,
    pub records_truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkillAvailability {
    pub provider_id: String,
    pub provider_name: String,
    pub status: String,
    pub delivery: String,
    pub usable: bool,
    pub supports_arguments: bool,
    pub reload: String,
    pub documentation_url: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkillConflict {
    pub skill_id: String,
    pub name: String,
    pub slash_command: String,
    pub content_digest: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub slash_command: String,
    pub aliases: Vec<String>,
    pub content_digest: String,
    pub source_kind: String,
    pub conflicts: Vec<RemoteSkillConflict>,
    pub availability: Vec<RemoteSkillAvailability>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSkillsList {
    pub skills: Vec<RemoteSkill>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemotePluginEntry {
    pub id: String,
    pub display_name: String,
    pub summary: String,
    pub category: String,
    pub auth_kind: String,
    pub flow: String,
    pub endpoint_configurable: bool,
    pub documentation_url: String,
    pub permissions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemotePluginConnection {
    pub plugin_id: String,
    pub connected_at: u64,
    pub auth_kind: String,
    pub status: String,
    pub account_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemotePluginsState {
    pub store_available: bool,
    pub entries: Vec<RemotePluginEntry>,
    pub connections: Vec<RemotePluginConnection>,
    pub enabled_agents: BTreeMap<String, Vec<String>>,
    pub entries_truncated: bool,
    pub connections_truncated: bool,
}

impl From<crate::git::GitContext> for RemoteGitStatus {
    fn from(context: crate::git::GitContext) -> Self {
        let mut repository_warnings = context.repository_warnings;
        let changed_files_preview = context
            .changed_files_preview
            .into_iter()
            .map(|file| RemoteGitChangedFile {
                path: safe_relative_git_path(&file.path, &mut repository_warnings),
                status: file.status,
            })
            .collect();

        Self {
            is_repository: context.is_repository,
            current_branch: context.current_branch,
            head_commit_short: context.head_commit_short,
            has_uncommitted_changes: context.has_uncommitted_changes,
            staged_file_count: context.staged_file_count,
            modified_file_count: context.modified_file_count,
            untracked_file_count: context.untracked_file_count,
            conflicted_file_count: context.conflicted_file_count,
            changed_files_preview,
            repository_warnings,
            recent_commits: Vec::new(),
        }
    }
}

impl From<crate::git::GitDiff> for RemoteGitDiff {
    fn from(diff: crate::git::GitDiff) -> Self {
        let crate::git::GitDiff {
            files: diff_files,
            truncated: diff_truncated,
        } = diff;
        let mut repository_warnings = Vec::new();
        let files = diff_files
            .into_iter()
            .map(|file| RemoteGitDiffFile {
                path: safe_relative_git_path(&file.path, &mut repository_warnings),
                status: file.status,
                binary: file.binary,
                patch: file.patch,
                truncated: file.truncated,
            })
            .collect();

        // A diff has no separate warning field. Preserve the same path-safety
        // behavior as status without adding an unbounded diagnostic channel.
        if repository_warnings.is_empty() {
            Self {
                files,
                truncated: diff_truncated,
            }
        } else {
            Self {
                files,
                truncated: true,
            }
        }
    }
}

fn safe_relative_git_path(path: &str, warnings: &mut Vec<String>) -> String {
    let candidate = Path::new(path);
    let safe = candidate.components().all(|component| {
        !matches!(
            component,
            Component::Prefix(_) | Component::RootDir | Component::ParentDir
        )
    });
    if safe && !path.is_empty() && path.len() <= 1_024 {
        path.to_string()
    } else {
        if !warnings
            .iter()
            .any(|warning| warning == "One or more Git paths were hidden for safety.")
        {
            warnings.push("One or more Git paths were hidden for safety.".to_string());
        }
        "<hidden path>".to_string()
    }
}

impl From<&records::ProjectRecord> for ProjectSummary {
    fn from(project: &records::ProjectRecord) -> Self {
        Self {
            id: project.id.clone(),
            name: project.name.clone(),
            created_at: project.created_at,
            last_opened_at: project.last_opened_at,
            languages: project.languages.clone(),
            frameworks: project.frameworks.clone(),
            is_git_repository: project.is_git_repository,
        }
    }
}

/// The saved terminal grid as seen by a paired client. This is intentionally
/// separate from `workspaces::WorkspaceConfiguration`: the desktop record can
/// contain absolute folders, while the remote shape contains only a safe,
/// project-relative working-directory label.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkspaceLayout {
    pub preset_id: String,
    pub rows: u32,
    pub columns: u32,
    pub terminal_count: u32,
    pub custom: bool,
    pub pane_sizes: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkspaceTerminal {
    pub id: String,
    pub pane_id: String,
    pub position: u32,
    /// The configured runtime identifier, never an executable path.
    pub runtime_id: Option<String>,
    pub role: Option<String>,
    pub display_name: String,
    /// Relative to the registered project root. `None` means the project root
    /// or that the stored folder could not be safely represented.
    pub working_dir: Option<String>,
    /// Present only while this pane owns a live desktop runtime session.
    pub live_session: Option<RuntimeSessionSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWorkspaceSummary {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub name: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub last_opened_at: u64,
    pub product_mode: String,
    pub layout: RemoteWorkspaceLayout,
    pub terminals: Vec<RemoteWorkspaceTerminal>,
}

/// A bounded ProofSwarm view for a paired operator. The desktop's swarm
/// records contain board/worktree paths and full proof-package metadata; none
/// of those cross the relay. IDs remain stable so a mobile operator can open a
/// live pane or send a directive without learning the desktop filesystem.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSwarmRun {
    pub id: String,
    pub name: String,
    pub status: String,
    pub mission: String,
    pub target_branch: String,
    pub base_commit: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub closed_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSwarmTask {
    pub id: String,
    pub title: String,
    pub role: String,
    pub status: String,
    pub dependencies: Vec<String>,
    pub retry_count: u8,
    pub verified_commit: Option<String>,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSwarmAgent {
    pub id: String,
    pub task_id: String,
    pub handle: String,
    pub role: String,
    pub status: String,
    pub runtime_id: String,
    pub model_id: Option<String>,
    pub terminal_configuration_id: String,
    pub runtime_session_id: Option<String>,
    pub last_activity_at: u64,
    pub pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSwarmMessage {
    pub id: String,
    pub sender_agent_id: Option<String>,
    pub sender_handle: Option<String>,
    pub user_origin: bool,
    pub recipient_agent_ids: Vec<String>,
    pub recipient_handles: Vec<String>,
    pub message_type: String,
    pub subject: String,
    pub content: String,
    pub priority: String,
    pub created_at: u64,
    pub acknowledged_at: Option<u64>,
    pub delivery_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSwarmDashboard {
    pub workspace_configuration_id: String,
    pub workspace_name: String,
    pub project_id: String,
    pub project_name: String,
    pub run: Option<RemoteSwarmRun>,
    pub tasks: Vec<RemoteSwarmTask>,
    pub agents: Vec<RemoteSwarmAgent>,
    pub messages: Vec<RemoteSwarmMessage>,
    pub sessions: Vec<RuntimeSessionSummary>,
}

/// ProofCheck deliberately sends the same evidence-backed status a person
/// needs to decide what to do, not raw scan files, command output, or absolute
/// project paths. Finding descriptions are bounded again at this boundary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProofCheckProfile {
    pub project_type: String,
    pub frameworks: Vec<String>,
    pub languages: Vec<String>,
    pub package_managers: Vec<String>,
    pub has_backend: bool,
    pub has_frontend: bool,
    pub has_database: bool,
    pub has_api: bool,
    pub has_authentication: bool,
    pub has_ai: bool,
    pub has_containers: bool,
    pub has_infrastructure: bool,
    pub has_mobile: bool,
    pub is_git_repo: bool,
    pub is_empty: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProofCheckFinding {
    pub id: String,
    pub code: String,
    pub category: String,
    pub title: String,
    pub description: String,
    pub severity: String,
    pub confidence: u8,
    pub status: String,
    pub triage: String,
    pub file: Option<String>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub recommendation: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProofCheckScan {
    pub id: String,
    pub number: u32,
    pub mode: String,
    pub status: String,
    pub started_at: u64,
    pub finished_at: Option<u64>,
    pub launch_score: Option<u32>,
    pub security_score: Option<u32>,
    pub verdict: Option<String>,
    pub summary: Option<String>,
    pub files_analyzed: u32,
    pub dependencies_checked: u32,
    pub routes_tested: u32,
    pub findings: Vec<RemoteProofCheckFinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProofCheckWorkspace {
    pub id: String,
    pub name: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub profile: RemoteProofCheckProfile,
    pub created_at: u64,
    pub last_scan_at: Option<u64>,
    pub folder_accessible: bool,
    pub scans: Vec<RemoteProofCheckScan>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentProviderInfo {
    pub id: String,
    pub display_name: String,
    pub model_id: Option<String>,
    pub effort: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SessionKind {
    Runtime,
    AgentRun,
    AgentConversation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSessionSummary {
    pub id: String,
    pub project_id: String,
    pub task_id: Option<String>,
    pub agent_role: String,
    pub runtime_id: String,
    pub runtime_name: String,
    pub runtime_version: Option<String>,
    pub status: String,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub exit_code: Option<i32>,
    pub termination_reason: Option<String>,
    pub parent_session_id: Option<String>,
    pub agent_run_id: Option<String>,
    pub workspace_configuration_id: Option<String>,
    pub terminal_configuration_id: Option<String>,
    pub transport: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRuntimeModelEffort {
    pub effort: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRuntimeModel {
    pub id: String,
    pub display_name: String,
    pub description: String,
    pub default_reasoning_effort: String,
    pub supported_reasoning_efforts: Vec<RemoteRuntimeModelEffort>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRuntimeModelsState {
    pub session_id: String,
    pub current_model_id: Option<String>,
    pub current_effort: Option<String>,
    pub models: Vec<RemoteRuntimeModel>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunSummary {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub agent_role: String,
    pub status: String,
    pub provider: AgentProviderInfo,
    pub started_at: u64,
    pub completed_at: Option<u64>,
    pub duration_ms: Option<u64>,
    pub parent_run_id: Option<String>,
    pub workspace_configuration_id: Option<String>,
    pub terminal_configuration_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentEventSummary {
    pub id: String,
    pub agent_run_id: String,
    pub sequence: u32,
    pub event_type: String,
    pub message: String,
    pub created_at: u64,
}

impl From<&records::AgentEventRecord> for AgentEventSummary {
    fn from(event: &records::AgentEventRecord) -> Self {
        Self {
            id: event.id.clone(),
            agent_run_id: event.agent_run_id.clone(),
            sequence: event.sequence,
            event_type: event.event_type.clone(),
            message: event.message.clone(),
            created_at: event.created_at,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ConversationMessageRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAgentConversationSummary {
    pub id: String,
    pub title: String,
    pub status: String,
    pub created_at: u64,
    pub updated_at: u64,
    /// Project/folder context for Code chats. The folder is always relative to
    /// the registered project root; absolute Desktop paths stay private.
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    pub provider: AgentProviderInfo,
    pub working_directory: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAgentProfile {
    pub id: String,
    pub name: String,
    pub persona_id: Option<String>,
    pub provider: AgentProviderInfo,
    pub provider_status: String,
    pub model_id: Option<String>,
    pub effort: Option<String>,
    pub computer_use: bool,
    pub created_at: u64,
    pub updated_at: u64,
    pub conversations: Vec<RemoteAgentConversationSummary>,
    pub plugins: Vec<RemoteProviderStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    pub id: String,
    pub conversation_id: String,
    pub role: ConversationMessageRole,
    pub content: String,
    #[serde(default)]
    pub metadata: serde_json::Value,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Conversation {
    pub id: String,
    pub project_id: Option<String>,
    pub agent_id: Option<String>,
    /// Project-relative folder used to launch this conversation.
    pub working_directory: Option<String>,
    pub provider: AgentProviderInfo,
    /// Provider continuation/thread id. It is not a FlagForge AI runtime
    /// session id, AgentRunRecord id, or frontend chatKey.
    pub provider_session_id: Option<String>,
    pub status: String,
    pub last_error: Option<String>,
    pub messages: Vec<ConversationMessage>,
    pub history_truncated: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSessionList {
    pub project_id: String,
    /// Live/in-memory runtime sessions. Their ids use `ses_...`.
    pub runtime_sessions: Vec<RuntimeSessionSummary>,
    /// Persisted AgentRunRecords. Their ids use `run_...` and are not runtime
    /// session ids, even when `agent_run_id` links the two.
    pub agent_runs: Vec<AgentRunSummary>,
    /// Rust-owned Agent Mode conversations with a project id. Their ids use
    /// `acv_...`; the legacy frontend `chatKey` is intentionally not exposed.
    pub conversations: Vec<Conversation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAttentionOption {
    pub id: String,
    pub label: String,
    pub description: String,
}

/// A bounded, actionable-looking summary of state that still requires the
/// person. It deliberately contains no terminal transcript, prompt body, or
/// model reasoning; actions remain behind their existing Desktop safety gates.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAttentionItem {
    pub id: String,
    pub project_id: String,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub request_id: Option<String>,
    pub blocking: bool,
    pub requires_shared_folder_acknowledgement: bool,
    pub created_at: u64,
    pub options: Vec<RemoteAttentionOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind", content = "id")]
pub enum SessionTarget {
    RuntimeSession(String),
    AgentRun(String),
    AgentConversation(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum SessionDetail {
    Runtime { session: RuntimeSessionSummary },
    AgentRun { run: AgentRunSummary },
    AgentConversation { conversation: Conversation },
}
