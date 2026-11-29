//! The local workspace: stable-id records for projects, tasks and plans, plus
//! the empty tables the future multi-agent workspace will fill.
//!
//! Everything lives in FlagForge AI's own app-data folder. Nothing is ever written
//! into a user's project.

use crate::brain;
use crate::classify::{ModelDecision, ModelTier, TaskClassification};
use crate::context::ProjectContext;
use crate::conversation;
use crate::credentials::{redact, redact_json};
use crate::manager;
use crate::plan::TaskPlan;
use crate::store::now_millis;
use crate::task::{PlanResult, ProjectTaskState, TaskRequest, TaskStatus};
use crate::workspaces::WorkspaceConfiguration;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// 1 folded in the old task-state file, 2 the old recent-projects list, and 3
/// re-runs both after the provider-aware schema change so anything a failed
/// parse skipped is recovered. Imports are idempotent, so re-running is safe.
/// 4 adds saved workspace configurations, which start empty on an older file.
/// 5 adds the Manager's records, which start empty the same way.
/// 6 adds the CLI Manager Brain's records, again empty on an older file.
/// 7 adds the Manager conversation and its messages, empty the same way.
/// 8 adds the Manager's clarification questions, again empty on an older file.
/// 9 adds what agents claimed and what FlagForge AI actually checked, which start
/// empty the same way — an assignment stored before verification existed is
/// unverified rather than retroactively complete.
/// 10 adds approved-proposal worktree isolation and exact-HEAD acknowledgements.
/// 11 adds ProofSwarm run, assignment, and visible-agent session records.
/// 12 adds attributed messages and structured completion claims.
/// 13 adds verification criteria and explicit user confirmations.
/// 14 adds integration, merge, rollback, and exported proof-package records.
/// 16 adds stack tasks — the per-prompt worktree attempts — empty on an older
/// file the same way.
/// 18 adds automations and their runs, empty on an older file the same way.
/// 19 adds ProofCheck runs, empty on an older file the same way.
/// 20 adds ProofCheck 2.0 workspaces and their project scans, empty on an older
/// file the same way.
/// 21 makes provider Auto mode the default for every newly started terminal.
/// 22 adds Rust-owned Agent Mode conversations, empty on an older file.
pub const WORKSPACE_VERSION: u32 = 22;

const fn default_auto_permissions() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRecord {
    pub id: String,
    pub canonical_path: String,
    pub name: String,
    pub created_at: u64,
    pub last_opened_at: u64,
    #[serde(default)]
    pub languages: Vec<String>,
    #[serde(default)]
    pub frameworks: Vec<String>,
    #[serde(default)]
    pub is_git_repository: bool,
    #[serde(default)]
    pub last_detection_at: u64,
    #[serde(default)]
    pub detection_warnings: Vec<String>,
    #[serde(default = "default_true")]
    pub folder_accessible: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    pub id: String,
    pub project_id: String,
    pub prompt: String,
    pub status: TaskStatus,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanRecord {
    pub id: String,
    pub task_id: String,
    pub classification: TaskClassification,
    pub model_decision: ModelDecision,
    pub plan: TaskPlan,
    /// Kept alongside the plan so a reopened plan can be shown exactly as built.
    pub context: ProjectContext,
    /// The planner run that produced this plan. `None` for plans stored before
    /// runs existed — the UI says so rather than inventing a history.
    #[serde(default)]
    pub planner_run_id: Option<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AgentRole {
    Planner,
    Builder,
    Tester,
    Reviewer,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RunStatus {
    Queued,
    Running,
    Waiting,
    /// Verified success. A terminal session exiting is never enough for this.
    Completed,
    Failed,
    Cancelled,
    /// The run finished without anything verifying what it achieved — an
    /// interactive session the user stopped, or a process that simply exited.
    /// Honest where `Completed` would be a claim.
    Ended,
}

/// One attempt by one agent. Project- and task-scoped, never global.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunRecord {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub role: AgentRole,
    pub status: RunStatus,
    /// The tier FlagForge AI routed to. `None` for a run FlagForge AI did not route
    /// — an interactive CLI session picks its own model.
    #[serde(default)]
    pub selected_model_tier: Option<ModelTier>,
    pub provider_id: String,
    pub model_id: String,
    pub started_at: u64,
    pub completed_at: Option<u64>,
    pub duration_ms: Option<u64>,
    pub estimated_cost_usd: f64,
    /// Reserved for child runs; always null for planner runs today.
    pub parent_run_id: Option<String>,
    /// Redacted before it is stored.
    pub error_summary: Option<String>,
    /// Which saved workspace and pane this run belongs to. Absent on runs
    /// recorded before panes owned sessions, and never guessed for them: a
    /// planner run has no pane, and an old terminal run's pane is unknowable.
    #[serde(default)]
    pub workspace_configuration_id: Option<String>,
    #[serde(default)]
    pub terminal_configuration_id: Option<String>,
}

/// Which pane a run belongs to. Empty for a run that has no pane, such as
/// planning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOwnership {
    pub workspace_configuration_id: Option<String>,
    pub terminal_configuration_id: Option<String>,
}

/// Append-only operational log for a run. Never holds reasoning or scratch work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentEventRecord {
    pub id: String,
    pub project_id: String,
    pub task_id: String,
    pub agent_run_id: String,
    /// 1-based and strictly increasing inside a run.
    pub sequence: u32,
    pub event_type: String,
    pub message: String,
    pub created_at: u64,
    pub metadata: serde_json::Value,
}

/// Rust-owned Agent Mode conversation. `frontend_chat_key` remains only as a
/// compatibility bridge; it is not this record's FlagForge AI id. Current Agent
/// Mode is global, so `project_id` is optional until the UI supplies one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentConversationRecord {
    pub id: String,
    pub frontend_chat_key: String,
    /// Canonical sidebar title shared by desktop and remote clients.
    #[serde(default)]
    pub title: Option<String>,
    pub project_id: Option<String>,
    /// Project-relative folder selected for a Code chat. Absolute paths never
    /// leave the Desktop process and older Agent Mode records remain rooted in
    /// FlagForge AI's private runtime folder when this is absent.
    #[serde(default)]
    pub working_directory: Option<String>,
    pub agent_id: Option<String>,
    pub provider_id: String,
    pub model_id: Option<String>,
    pub effort: Option<String>,
    pub provider_session_id: Option<String>,
    pub status: AgentConversationStatus,
    pub last_error: Option<String>,
    pub created_at: u64,
    pub updated_at: u64,
}

/// Desktop-authored identity and launch preferences. Credentials remain in the host store.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfileRecord {
    pub id: String,
    pub name: String,
    pub persona_id: Option<String>,
    pub provider_id: String,
    pub model_id: Option<String>,
    pub effort: Option<String>,
    pub brief: Option<String>,
    pub computer_use: bool,
    pub created_at: u64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AgentConversationStatus {
    Idle,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AgentConversationMessageRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentConversationMessage {
    pub id: String,
    pub conversation_id: String,
    pub role: AgentConversationMessageRole,
    pub content: String,
    /// Bounded non-secret turn provenance, such as skill id/digest/delivery.
    /// The user prompt remains in `content`; this field never carries the
    /// expanded skill instructions or arguments.
    #[serde(default)]
    pub metadata: serde_json::Value,
    pub created_at: u64,
}

/// Reserved for the multi-agent milestone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRecord {
    pub id: String,
    pub task_id: String,
    pub agent_run_id: Option<String>,
    pub evidence_type: String,
    pub status: String,
    pub summary: String,
    pub created_at: u64,
}

/// Reserved for the multi-agent milestone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewResultRecord {
    pub id: String,
    pub task_id: String,
    pub reviewer_run_id: Option<String>,
    pub status: String,
    pub findings: Vec<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub version: u32,
    /// Surfaced in the UI when a legacy file could not be read. Derived on every
    /// load rather than stored, so a warning disappears once the cause is gone.
    #[serde(skip)]
    pub migration_warnings: Vec<String>,
    /// Set once the legacy files have been folded in, so a later launch never
    /// imports the same project twice. A file that failed to parse leaves the
    /// flag clear so the import is retried.
    #[serde(default)]
    pub imported_legacy_task_state: bool,
    #[serde(default)]
    pub imported_legacy_projects: bool,
    /// True when the stored file existed but could not be parsed. Nothing is
    /// ever written back over it.
    #[serde(skip)]
    pub read_only: bool,
    /// True when this workspace differs from what is on disk because a
    /// migration ran. Cleared once the migrated copy is safely persisted.
    #[serde(skip)]
    pub migrated: bool,
    pub projects: Vec<ProjectRecord>,
    pub tasks: Vec<TaskRecord>,
    pub plans: Vec<PlanRecord>,
    /// Empty until the multi-agent milestone.
    pub agent_runs: Vec<AgentRunRecord>,
    pub agent_events: Vec<AgentEventRecord>,
    pub evidence: Vec<EvidenceRecord>,
    pub review_results: Vec<ReviewResultRecord>,
    /// Saved terminal grids. Absent in files written before they existed, so a
    /// missing list is an empty one rather than an unreadable workspace.
    #[serde(default)]
    pub workspace_configurations: Vec<WorkspaceConfiguration>,
    /// The Manager's own records. Every one is absent in a file written before
    /// the Manager existed, which loads as empty rather than as a failure — the
    /// same migration the terminal grids got.
    #[serde(default)]
    pub manager_requests: Vec<manager::ManagerRequest>,
    #[serde(default)]
    pub manager_task_graphs: Vec<manager::ManagerTaskGraph>,
    /// Versioned, immutable ProofSwarm review snapshots. They contain plans and
    /// generated prompts only; approval does not allocate or launch anything.
    #[serde(default)]
    pub swarm_proposals: Vec<manager::SwarmProposalRecord>,
    /// Rust-owned Git isolation records for approved ProofSwarm assignments.
    #[serde(default)]
    pub swarm_worktrees: Vec<crate::worktrees::WorktreeRecord>,
    #[serde(default)]
    pub swarm_dirty_acknowledgements: Vec<crate::worktrees::DirtyCheckoutAcknowledgement>,
    #[serde(default)]
    pub swarm_runs: Vec<crate::swarm::SwarmRunRecord>,
    #[serde(default)]
    pub swarm_tasks: Vec<crate::swarm::SwarmTaskRecord>,
    #[serde(default)]
    pub swarm_agents: Vec<crate::swarm::SwarmAgentRecord>,
    #[serde(default)]
    pub swarm_messages: Vec<crate::swarm::AgentMessage>,
    #[serde(default)]
    pub swarm_completion_reports: Vec<crate::swarm::SwarmCompletionReport>,
    #[serde(default)]
    pub swarm_verification_criteria: Vec<crate::swarm::SwarmVerificationCriterion>,
    #[serde(default)]
    pub swarm_user_confirmations: Vec<crate::swarm::SwarmUserConfirmation>,
    #[serde(default)]
    pub swarm_merges: Vec<crate::swarm::SwarmMergeRecord>,
    #[serde(default)]
    pub swarm_proof_packages: Vec<crate::swarm::ProofPackageRecord>,
    #[serde(default)]
    pub manager_dispatches: Vec<manager::PromptDispatchRecord>,
    #[serde(default)]
    pub manager_events: Vec<manager::ManagerEventRecord>,
    /// The CLI Manager Brain's records. Absent in a version-5 file, which loads
    /// as empty rather than as a failure.
    ///
    /// None of these holds a credential, a token, an environment variable, a
    /// transcript, or anything a model was thinking — only what was asked, what
    /// came back, what FlagForge AI made of it, and when.
    #[serde(default)]
    pub manager_brain_sessions: Vec<brain::ManagerBrainSession>,
    #[serde(default)]
    pub manager_context_metadata: Vec<brain::ManagerContextPackageMetadata>,
    #[serde(default)]
    pub manager_proposal_versions: Vec<brain::CliManagerProposalVersion>,
    #[serde(default)]
    pub manager_brain_events: Vec<brain::ManagerBrainEvent>,
    #[serde(default)]
    pub manager_answers: Vec<StoredUserAnswer>,
    /// The conversational Manager's records. Absent in a version-6 file, which
    /// loads as empty rather than as a failure — the same migration every
    /// Manager record got.
    ///
    /// A message holds only text FlagForge AI already showed on screen: no
    /// transcript, no terminal output, no reasoning, and nothing that looked
    /// like a credential, which is removed before a message is ever stored.
    #[serde(default)]
    pub manager_conversations: Vec<conversation::ManagerConversation>,
    #[serde(default)]
    pub manager_conversation_messages: Vec<conversation::ManagerConversationMessage>,
    /// Rust-owned Agent Mode history. Absent before schema v22.
    #[serde(default)]
    pub agent_conversations: Vec<AgentConversationRecord>,
    #[serde(default)]
    pub agent_profiles: Vec<AgentProfileRecord>,
    #[serde(default)]
    pub agent_conversation_messages: Vec<AgentConversationMessage>,
    /// Questions the Manager asked and what the user chose. Absent in a
    /// version-7 file, which loads as empty rather than as a failure.
    #[serde(default)]
    pub manager_clarifications: Vec<crate::refine::ClarificationQuestion>,
    /// What each agent said it did. Absent in a version-8 file, which loads as
    /// empty rather than as a failure.
    ///
    /// A claim, never a result: nothing downstream may read one of these as
    /// proof, and an assignment is never completed because one says so.
    #[serde(default)]
    pub agent_completion_reports: Vec<crate::verify::AgentCompletionReport>,
    /// What FlagForge AI actually checked, and what the check said. The only
    /// thing that may move an assignment to completed.
    #[serde(default)]
    pub verification_results: Vec<crate::verify::VerificationResult>,
    /// One prompt's isolated worktree attempt each. Absent in a version-15
    /// file, which loads as empty rather than as a failure.
    #[serde(default)]
    pub stack_tasks: Vec<crate::stack::StackTaskRecord>,
    /// What the user changed about an agent: its executable, its arguments, and
    /// for a custom agent the *names* of variables to forward. Absent in an
    /// older file, which loads as empty rather than as a failure.
    ///
    /// Never a credential. A forwarded variable is stored by name and read from
    /// the user's own shell at spawn time; no value is written here, and
    /// `agents::validate_override` refuses anything that is not a bare name.
    #[serde(default)]
    pub agent_overrides: Vec<crate::agents::AgentOverride>,
    /// Whether every pane opens in its agent's own Auto mode. Enabled by
    /// default and changeable in Settings.
    ///
    /// Absent in an older file, which loads as the current default.
    #[serde(default = "default_auto_permissions")]
    pub auto_permissions: bool,
    /// Per-agent third-party gateway overrides: a base URL and an optional
    /// model, never the key itself. Absent in an older file, which loads as
    /// empty rather than as a failure.
    #[serde(default)]
    pub agent_gateways: Vec<crate::agents::GatewayOverride>,
    /// Extra sign-ins per CLI. Each is a directory name, never a credential.
    #[serde(default)]
    pub provider_accounts: Vec<crate::accounts::ProviderAccount>,
    /// Saved automations and their run history. Absent in a version-17 file,
    /// which loads as empty rather than as a failure.
    ///
    /// A run record holds statuses, timestamps, timeline lines and gate
    /// verdicts — every free-text line passes through redaction before it is
    /// stored, and raw command output stays on disk beside the gate logs.
    #[serde(default)]
    pub automations: Vec<crate::automations::AutomationRecord>,
    #[serde(default)]
    pub automation_runs: Vec<crate::automations::AutomationRunRecord>,
    /// ProofCheck launch-readiness runs. Absent in a version-18 file, which
    /// loads as empty rather than as a failure.
    ///
    /// A run holds findings, evidence excerpts, the scoring breakdown and the
    /// verdict — every free-text line passes through redaction before it is
    /// stored, and credentials supplied for a run are never stored at all.
    #[serde(default)]
    pub proofcheck_runs: Vec<crate::proofcheck::ProofCheckRunRecord>,
    /// ProofCheck 2.0 workspaces: a remembered project directory, its
    /// discovered profile, and the history of project scans run against it.
    /// Added after v19, so an older file loads with none.
    #[serde(default)]
    pub proofcheck_workspaces: Vec<crate::proofcheck::workspace::ProofCheckWorkspace>,
}

/// One answer to one Manager question, kept with the request it belongs to so a
/// re-run can be given what the last round learned.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StoredUserAnswer {
    pub manager_request_id: String,
    #[serde(flatten)]
    pub answer: brain::UserAnswer,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            version: WORKSPACE_VERSION,
            migration_warnings: Vec::new(),
            imported_legacy_task_state: false,
            imported_legacy_projects: false,
            read_only: false,
            migrated: false,
            projects: Vec::new(),
            tasks: Vec::new(),
            plans: Vec::new(),
            agent_runs: Vec::new(),
            agent_events: Vec::new(),
            evidence: Vec::new(),
            review_results: Vec::new(),
            workspace_configurations: Vec::new(),
            manager_requests: Vec::new(),
            manager_task_graphs: Vec::new(),
            swarm_proposals: Vec::new(),
            swarm_worktrees: Vec::new(),
            swarm_dirty_acknowledgements: Vec::new(),
            swarm_runs: Vec::new(),
            swarm_tasks: Vec::new(),
            swarm_agents: Vec::new(),
            swarm_messages: Vec::new(),
            swarm_completion_reports: Vec::new(),
            swarm_verification_criteria: Vec::new(),
            swarm_user_confirmations: Vec::new(),
            swarm_merges: Vec::new(),
            swarm_proof_packages: Vec::new(),
            manager_dispatches: Vec::new(),
            manager_events: Vec::new(),
            manager_brain_sessions: Vec::new(),
            manager_context_metadata: Vec::new(),
            manager_proposal_versions: Vec::new(),
            manager_brain_events: Vec::new(),
            manager_answers: Vec::new(),
            manager_conversations: Vec::new(),
            manager_conversation_messages: Vec::new(),
            agent_conversations: Vec::new(),
            agent_profiles: Vec::new(),
            agent_conversation_messages: Vec::new(),
            manager_clarifications: Vec::new(),
            agent_completion_reports: Vec::new(),
            verification_results: Vec::new(),
            stack_tasks: Vec::new(),
            agent_overrides: Vec::new(),
            auto_permissions: true,
            agent_gateways: Vec::new(),
            provider_accounts: Vec::new(),
            automations: Vec::new(),
            automation_runs: Vec::new(),
            proofcheck_runs: Vec::new(),
            proofcheck_workspaces: Vec::new(),
        }
    }
}

/// Everything FlagForge AI knows about one assignment's ending: what the agent
/// claimed, and what was really checked.
pub fn assignment_outcome<'a>(
    workspace: &'a Workspace,
    assignment_id: &str,
) -> (
    Option<&'a crate::verify::AgentCompletionReport>,
    Vec<&'a crate::verify::VerificationResult>,
) {
    let report = workspace
        .agent_completion_reports
        .iter()
        .filter(|entry| entry.assignment_id == assignment_id)
        .max_by_key(|entry| entry.created_at);
    let results = workspace
        .verification_results
        .iter()
        .filter(|entry| entry.assignment_id == assignment_id)
        .collect();
    (report, results)
}

fn next_id(prefix: &str, existing: usize) -> String {
    format!("{prefix}_{}_{existing}", now_millis())
}

/// The legacy `task-state.json` shape: project path to draft and latest plan.
type LegacyState = std::collections::BTreeMap<String, ProjectTaskState>;

/// Where the legacy files live. Read for migration, never written again and
/// never deleted in this milestone.
pub struct LegacyFiles<'a> {
    pub task_state: &'a Path,
    pub recent_projects: &'a Path,
}

/// Reads a legacy file, distinguishing "absent" from "present but unreadable"
/// so a corrupt file becomes a visible warning instead of silent data loss.
fn read_legacy<T: serde::de::DeserializeOwned + Default>(
    file: &Path,
    label: &str,
) -> Result<T, String> {
    let unreadable = |error: &dyn std::fmt::Display| {
        format!(
            "{label} could not be read ({error}). It was left untouched on disk and nothing was imported from it; FlagForge AI will try again next launch."
        )
    };
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        // Absent is not a failure: there is simply nothing to import.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(T::default());
        }
        // Present but unreadable — invalid UTF-8, a directory, no permission.
        // Returning the error is what keeps `imported_legacy_*` false, so the
        // import is retried instead of being recorded as having happened.
        Err(error) => return Err(unreadable(&error)),
    };
    serde_json::from_str(&text).map_err(|error| unreadable(&error))
}

/// The workspace a file that is there but unreadable produces: empty, and
/// marked read-only so nothing can overwrite whatever the file still holds.
///
/// The warning names the original deliberately. Nothing is copied on this path
/// — `persist_migration` bails out on `read_only` — so promising a copy would
/// send the user looking for a file that was never written.
fn unreadable_workspace(file: &Path, reason: &str) -> Workspace {
    Workspace {
        version: WORKSPACE_VERSION,
        read_only: true,
        migration_warnings: vec![format!(
            "The stored workspace could not be read ({reason}). FlagForge AI is running without it and has not changed it — your file is still at {}.",
            file.display()
        )],
        ..Workspace::default()
    }
}

/// Loads the workspace and brings it up to [`WORKSPACE_VERSION`]. A corrupt
/// workspace starts empty rather than blocking the app; a corrupt legacy file
/// produces a warning the UI can show.
pub fn load(file: &Path, legacy: LegacyFiles<'_>) -> Workspace {
    let existing = match fs::read_to_string(file) {
        Ok(text) => Some(text),
        // Absent is not a failure: there is simply nothing stored yet.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        // Present but unreadable — invalid UTF-8, a directory, no permission.
        // That is a corrupt file, not an absent one, so it takes the same
        // read-only guard a parse failure takes.
        Err(error) => return unreadable_workspace(file, &error.to_string()),
    };

    // A workspace that was never written starts at version 0 so every migration
    // runs once; a stored one keeps whatever version it recorded.
    let mut workspace = match existing.as_deref().map(serde_json::from_str::<Workspace>) {
        Some(Ok(workspace)) => workspace,
        Some(Err(error)) => return unreadable_workspace(file, &error.to_string()),
        None => Workspace {
            version: 0,
            ..Workspace::default()
        },
    };

    // A version bump re-runs the imports once: a previous launch may have set
    // the flag while a parse failure meant nothing was actually imported.
    let recover = workspace.version < WORKSPACE_VERSION;
    // Tracked as the migrations run rather than derived afterwards by
    // serialising the whole workspace and comparing it to the file. That
    // comparison was exact, but it cost a full serialize of every record on
    // *every* load — and the swarm heartbeat loads several times a second, for
    // the life of a run that only ever grows.
    let mut migrated = recover || existing.is_none();

    if recover || !workspace.imported_legacy_task_state {
        match read_legacy::<LegacyState>(legacy.task_state, "task-state.json") {
            Ok(state) => {
                merge_legacy_task_state(&mut workspace, state);
                workspace.imported_legacy_task_state = true;
                migrated = true;
            }
            Err(warning) => workspace.migration_warnings.push(warning),
        }
    }
    if recover || !workspace.imported_legacy_projects {
        match read_legacy::<Vec<crate::store::RecentProject>>(
            legacy.recent_projects,
            "recent-projects.json",
        ) {
            Ok(recent) => {
                merge_legacy_recent_projects(&mut workspace, recent);
                workspace.imported_legacy_projects = true;
                migrated = true;
            }
            Err(warning) => workspace.migration_warnings.push(warning),
        }
    }

    // Before v15 the parser replaced malformed pane output with sender-less
    // chat diagnostics. They carry no recoverable payload and misattribute the
    // event to ProofSwarm, so remove them once at load; new transport code
    // records textual fallback under the emitting agent instead.
    if workspace.version < 15 {
        let before = workspace.swarm_messages.len();
        workspace
            .swarm_messages
            .retain(|message| !crate::swarm::is_legacy_transport_diagnostic(message));
        migrated |= workspace.swarm_messages.len() != before;
    }

    // Auto is now the launch default. Apply it once to existing workspaces so
    // upgrading users get the same all-pane behavior as a fresh install; they
    // can still choose Ask afterwards in Settings.
    if workspace.version < 21 {
        workspace.auto_permissions = true;
        migrated = true;
    }

    workspace.version = WORKSPACE_VERSION;
    workspace.migrated = migrated;

    workspace
}

/// Folds the old recent-projects list into `Workspace.projects`, keeping the id
/// of any project already known by canonical path.
pub fn merge_legacy_recent_projects(
    workspace: &mut Workspace,
    recent: Vec<crate::store::RecentProject>,
) {
    for entry in recent {
        let path = entry.profile.path.clone();
        let detection = entry.profile.detection;

        match project_index(workspace, &path) {
            Some(index) => {
                let project = &mut workspace.projects[index];
                project.last_opened_at = project.last_opened_at.max(entry.last_opened);
                if project.languages.is_empty() {
                    project.languages = detection.languages.clone();
                }
                if project.frameworks.is_empty() {
                    project.frameworks = detection.framework.iter().cloned().collect();
                }
                project.is_git_repository = detection.is_git_repo;
            }
            None => {
                let id = next_id("prj", workspace.projects.len());
                workspace.projects.push(ProjectRecord {
                    id,
                    canonical_path: path,
                    name: entry.profile.name,
                    created_at: entry.last_opened,
                    last_opened_at: entry.last_opened,
                    languages: detection.languages,
                    frameworks: detection.framework.into_iter().collect(),
                    is_git_repository: detection.is_git_repo,
                    last_detection_at: entry.last_opened,
                    detection_warnings: Vec::new(),
                    folder_accessible: true,
                });
            }
        }
    }
}

/// Turns the old one-draft-per-project map into records. Never loses a draft or
/// a plan: every legacy entry becomes a project, a task and (if present) a plan.
pub fn merge_legacy_task_state(workspace: &mut Workspace, legacy: LegacyState) {
    let now = now_millis();

    for (path, state) in legacy {
        let name = Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());

        let Some(request) = state.draft.clone().or_else(|| {
            state
                .latest_plan
                .as_ref()
                .map(|plan| plan.task_request.clone())
        }) else {
            continue;
        };

        // A project already known by canonical path keeps its id.
        let project_id = match project_index(workspace, &path) {
            Some(index) => workspace.projects[index].id.clone(),
            None => {
                let record = ProjectRecord {
                    id: next_id("prj", workspace.projects.len()),
                    canonical_path: path.clone(),
                    name,
                    created_at: request.created_at.min(now),
                    last_opened_at: request.updated_at,
                    languages: Vec::new(),
                    frameworks: Vec::new(),
                    is_git_repository: false,
                    last_detection_at: 0,
                    detection_warnings: Vec::new(),
                    folder_accessible: true,
                };
                let id = record.id.clone();
                workspace.projects.push(record);
                id
            }
        };

        // An existing task holds the newer draft, so keep it and hang the
        // recovered plan off it. Otherwise the legacy task becomes the task.
        let task_id = match latest_task(workspace, &project_id) {
            Some(task) => task.id.clone(),
            None => {
                workspace.tasks.push(TaskRecord {
                    id: request.id.clone(),
                    project_id: project_id.clone(),
                    prompt: request.prompt.clone(),
                    status: request.status,
                    created_at: request.created_at,
                    updated_at: request.updated_at,
                });
                request.id.clone()
            }
        };

        let has_plan = workspace.plans.iter().any(|plan| plan.task_id == task_id);
        if let (false, Some(result)) = (has_plan, state.latest_plan) {
            workspace.plans.push(PlanRecord {
                id: result.plan.id.clone(),
                task_id,
                classification: result.classification,
                model_decision: result.decision,
                plan: result.plan,
                context: result.context,
                planner_run_id: None,
                created_at: result.task_request.updated_at,
            });
        }
    }
}

/// Makes each in-flight write's temporary file its own.
static TEMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A complete workspace replacement that has already been written, read back,
/// and parsed, but has not replaced the durable workspace yet.
///
/// Destructive multi-resource operations use this as their final preflight:
/// if the app-data folder is not writable or the serialized replacement is
/// invalid, they learn that before stopping a process or touching an artifact.
#[derive(Debug)]
pub struct StagedWorkspaceSave {
    temporary: PathBuf,
    destination: PathBuf,
    committed: bool,
}

impl StagedWorkspaceSave {
    pub fn commit(mut self) -> Result<(), String> {
        fs::rename(&self.temporary, &self.destination)
            .map_err(|error| format!("Could not replace the workspace: {error}"))?;
        self.committed = true;
        Ok(())
    }

    #[cfg(test)]
    fn temporary_path(&self) -> &Path {
        &self.temporary
    }
}

impl Drop for StagedWorkspaceSave {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

/// Writes through a temporary file that is read back and parsed before it is
/// renamed into place, so a half-written or unreadable workspace can never
/// replace a good one. Refuses outright when the stored file could not be read.
///
/// The read-back-and-reparse is what makes this a *preflight* rather than a
/// write, and it is why destructive operations stage before they destroy. It is
/// also the single most expensive thing the app does — a second full parse of
/// the whole workspace — so the heartbeat, which saves several times a minute
/// and destroys nothing, uses [`save`] and skips it.
pub fn stage_save(file: &Path, workspace: &Workspace) -> Result<StagedWorkspaceSave, String> {
    stage_save_inner(file, workspace, true)
}

fn stage_save_inner(
    file: &Path,
    workspace: &Workspace,
    verify: bool,
) -> Result<StagedWorkspaceSave, String> {
    if workspace.read_only {
        return Err(
            "The stored workspace could not be read, so FlagForge AI will not write over it. Your existing file is untouched."
                .to_string(),
        );
    }

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Could not create app data folder: {e}"))?;
    }

    let json = serde_json::to_string_pretty(workspace)
        .map_err(|e| format!("Could not serialize the workspace: {e}"))?;

    // Each write gets its own temporary file. A shared one is a race: two saves
    // in flight both write it, the first rename moves it away, and the second
    // fails with "no such file" having lost its own changes.
    let temporary = file.with_extension(format!(
        "json.{}.{}.tmp",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    fs::write(&temporary, &json).map_err(|e| format!("Could not save the workspace: {e}"))?;

    if verify {
        let written = fs::read_to_string(&temporary)
            .map_err(|e| format!("The temporary workspace could not be read back: {e}"))?;
        if let Err(error) = serde_json::from_str::<Workspace>(&written) {
            let _ = fs::remove_file(&temporary);
            return Err(format!(
                "The workspace FlagForge AI was about to write did not parse ({error}). Nothing was changed."
            ));
        }
    }

    Ok(StagedWorkspaceSave {
        temporary,
        destination: file.to_path_buf(),
        committed: false,
    })
}

/// The ordinary write: still through a temporary file and a rename, so a
/// half-written workspace can never replace a good one, but without the
/// read-back. Serialising already proved the value is representable, and the
/// rename is atomic — the extra parse only guards against the filesystem
/// handing back different bytes than it was given, which is not worth a full
/// re-parse of the workspace on every heartbeat.
pub fn save(file: &Path, workspace: &Workspace) -> Result<(), String> {
    stage_save_inner(file, workspace, false)?.commit()
}

/// Where the pre-migration copy is kept, beside the workspace itself.
pub fn backup_path(file: &Path) -> PathBuf {
    file.with_extension("pre-migration.json")
}

/// Backs the original up once, then writes the migrated workspace atomically.
/// The migrated flag is only cleared after both steps succeed.
pub fn persist_migration(file: &Path, workspace: &mut Workspace) -> Result<(), String> {
    if !workspace.migrated || workspace.read_only {
        return Ok(());
    }

    let backup = backup_path(file);
    if file.exists() && !backup.exists() {
        fs::copy(file, &backup)
            .map_err(|e| format!("Could not back up the existing workspace: {e}"))?;
    }

    save(file, workspace)?;
    workspace.migrated = false;
    Ok(())
}

fn project_index(workspace: &Workspace, canonical_path: &str) -> Option<usize> {
    workspace
        .projects
        .iter()
        .position(|project| project.canonical_path == canonical_path)
}

/// What opening a project refreshes. Passing `None` to [`touch_project`] leaves
/// the stored detection alone.
#[derive(Debug, Clone)]
pub struct ProjectDetection {
    pub languages: Vec<String>,
    pub frameworks: Vec<String>,
    pub is_git_repository: bool,
    pub detection_warnings: Vec<String>,
    pub folder_accessible: bool,
}

/// Records that a project was opened, creating it on first sight and refreshing
/// its detection. The id is stable once assigned.
pub fn touch_project(
    workspace: &mut Workspace,
    canonical_path: &str,
    name: &str,
    detection: Option<ProjectDetection>,
) -> String {
    let now = now_millis();
    match project_index(workspace, canonical_path) {
        Some(index) => {
            let project = &mut workspace.projects[index];
            project.last_opened_at = now;
            project.name = name.to_string();
            if let Some(detection) = detection {
                project.languages = detection.languages;
                project.frameworks = detection.frameworks;
                project.is_git_repository = detection.is_git_repository;
                project.detection_warnings = detection.detection_warnings;
                project.folder_accessible = detection.folder_accessible;
                project.last_detection_at = now;
            }
            project.id.clone()
        }
        None => {
            let detection = detection.unwrap_or(ProjectDetection {
                languages: Vec::new(),
                frameworks: Vec::new(),
                is_git_repository: false,
                detection_warnings: Vec::new(),
                folder_accessible: true,
            });
            let record = ProjectRecord {
                id: next_id("prj", workspace.projects.len()),
                canonical_path: canonical_path.to_string(),
                name: name.to_string(),
                created_at: now,
                last_opened_at: now,
                languages: detection.languages,
                frameworks: detection.frameworks,
                is_git_repository: detection.is_git_repository,
                last_detection_at: now,
                detection_warnings: detection.detection_warnings,
                folder_accessible: detection.folder_accessible,
            };
            let id = record.id.clone();
            workspace.projects.push(record);
            id
        }
    }
}

/// The newest task for a project. FlagForge AI keeps one per project today; the
/// schema already allows more.
fn latest_task<'a>(workspace: &'a Workspace, project_id: &str) -> Option<&'a TaskRecord> {
    workspace
        .tasks
        .iter()
        .filter(|task| task.project_id == project_id)
        .max_by_key(|task| task.updated_at)
}

fn to_request(task: &TaskRecord, canonical_path: &str) -> TaskRequest {
    TaskRequest {
        id: task.id.clone(),
        project_path: canonical_path.to_string(),
        prompt: task.prompt.clone(),
        created_at: task.created_at,
        updated_at: task.updated_at,
        status: task.status,
    }
}

/// The compatibility view the existing UI still speaks: one draft and one plan.
pub fn project_state(workspace: &Workspace, canonical_path: &str) -> ProjectTaskState {
    let Some(index) = project_index(workspace, canonical_path) else {
        return ProjectTaskState::default();
    };
    let project = &workspace.projects[index];

    let Some(task) = latest_task(workspace, &project.id) else {
        return ProjectTaskState::default();
    };
    let request = to_request(task, canonical_path);

    let latest_plan = workspace
        .plans
        .iter()
        .filter(|plan| plan.task_id == task.id)
        .max_by_key(|plan| plan.created_at)
        .map(|record| PlanResult {
            task_request: request.clone(),
            context: record.context.clone(),
            classification: record.classification.clone(),
            decision: record.model_decision.clone(),
            plan: record.plan.clone(),
        });

    ProjectTaskState {
        draft: Some(request),
        latest_plan,
    }
}

/// Creates or updates the project's single task, keeping its id and creation
/// time so a draft survives editing.
pub fn upsert_task(
    workspace: &mut Workspace,
    canonical_path: &str,
    name: &str,
    prompt: String,
    status: TaskStatus,
) -> TaskRequest {
    let project_id = touch_project(workspace, canonical_path, name, None);
    let now = now_millis();

    let existing = latest_task(workspace, &project_id).map(|task| task.id.clone());

    match existing {
        Some(id) => {
            let task = workspace
                .tasks
                .iter_mut()
                .find(|task| task.id == id)
                .expect("task just located");
            task.prompt = prompt;
            task.status = status;
            task.updated_at = now;
            to_request(task, canonical_path)
        }
        None => {
            let record = TaskRecord {
                id: next_id("task", workspace.tasks.len()),
                project_id,
                prompt,
                status,
                created_at: now,
                updated_at: now,
            };
            let request = to_request(&record, canonical_path);
            workspace.tasks.push(record);
            request
        }
    }
}

/// Stores a planning run. Only the newest plan per task is kept for now.
pub fn record_plan(
    workspace: &mut Workspace,
    task_id: &str,
    planner_run_id: Option<String>,
    context: ProjectContext,
    classification: TaskClassification,
    decision: ModelDecision,
    plan: TaskPlan,
) {
    workspace.plans.retain(|record| record.task_id != task_id);
    workspace.plans.push(PlanRecord {
        id: plan.id.clone(),
        task_id: task_id.to_string(),
        classification,
        model_decision: decision,
        plan,
        context,
        planner_run_id,
        created_at: now_millis(),
    });
}

/// The newest task's id for a project, when it has one.
pub fn latest_task_id(workspace: &Workspace, project_id: &str) -> Option<String> {
    latest_task(workspace, project_id).map(|task| task.id.clone())
}

/// Ends a run without claiming it succeeded. Used when an interactive session
/// finishes: something happened, but nothing verified what.
pub fn end_run(workspace: &mut Workspace, run_id: &str, summary: Option<&str>) {
    let Some(index) = run_index(workspace, run_id) else {
        return;
    };
    let now = now_millis();
    let run = &mut workspace.agent_runs[index];
    if matches!(run.status, RunStatus::Completed | RunStatus::Failed) {
        return;
    }
    run.status = RunStatus::Ended;
    run.completed_at = Some(now);
    run.duration_ms = Some(now.saturating_sub(run.started_at));
    run.error_summary = summary.map(redact);
}

/// Longest metadata JSON kept on an event, so history cannot grow unbounded.
const MAX_EVENT_METADATA_CHARS: usize = 2_000;

/// Starts a planner run. Every Create Plan press gets its own record: there is
/// no global active run, and a task may accumulate many.
#[allow(clippy::too_many_arguments)]
pub fn start_run(
    workspace: &mut Workspace,
    project_id: &str,
    task_id: &str,
    role: AgentRole,
    tier: Option<ModelTier>,
    provider_id: &str,
    model_id: &str,
    parent_run_id: Option<String>,
    ownership: RunOwnership,
) -> AgentRunRecord {
    let run = AgentRunRecord {
        id: next_id("run", workspace.agent_runs.len()),
        project_id: project_id.to_string(),
        task_id: task_id.to_string(),
        role,
        status: RunStatus::Queued,
        selected_model_tier: tier,
        provider_id: provider_id.to_string(),
        model_id: model_id.to_string(),
        started_at: now_millis(),
        completed_at: None,
        duration_ms: None,
        estimated_cost_usd: 0.0,
        parent_run_id,
        error_summary: None,
        workspace_configuration_id: ownership.workspace_configuration_id,
        terminal_configuration_id: ownership.terminal_configuration_id,
    };
    workspace.agent_runs.push(run.clone());
    run
}

fn run_index(workspace: &Workspace, run_id: &str) -> Option<usize> {
    workspace.agent_runs.iter().position(|run| run.id == run_id)
}

pub fn set_run_status(workspace: &mut Workspace, run_id: &str, status: RunStatus) {
    if let Some(index) = run_index(workspace, run_id) {
        workspace.agent_runs[index].status = status;
    }
}

/// Appends one event. Sequence numbers increase inside a run, metadata is
/// bounded, and every string is redacted before it is stored.
pub fn append_event(
    workspace: &mut Workspace,
    run: &AgentRunRecord,
    event_type: &str,
    message: &str,
    metadata: serde_json::Value,
) -> AgentEventRecord {
    let sequence = workspace
        .agent_events
        .iter()
        .filter(|event| event.agent_run_id == run.id)
        .count() as u32
        + 1;

    let metadata = redact_json(metadata);
    let metadata = if serde_json::to_string(&metadata)
        .map(|text| text.len())
        .unwrap_or(0)
        > MAX_EVENT_METADATA_CHARS
    {
        serde_json::json!({ "truncated": true, "reason": "metadata exceeded the event size limit" })
    } else {
        metadata
    };

    let event = AgentEventRecord {
        id: next_id("evt", workspace.agent_events.len()),
        project_id: run.project_id.clone(),
        task_id: run.task_id.clone(),
        agent_run_id: run.id.clone(),
        sequence,
        event_type: event_type.to_string(),
        message: redact(message),
        created_at: now_millis(),
        metadata,
    };
    workspace.agent_events.push(event.clone());
    event
}

pub fn complete_run(workspace: &mut Workspace, run_id: &str, estimated_cost_usd: f64) {
    let Some(index) = run_index(workspace, run_id) else {
        return;
    };
    let now = now_millis();
    let run = &mut workspace.agent_runs[index];
    run.status = RunStatus::Completed;
    run.completed_at = Some(now);
    run.duration_ms = Some(now.saturating_sub(run.started_at));
    run.estimated_cost_usd = estimated_cost_usd;
}

/// Marks a run failed. The run stays in history, and a previously saved plan is
/// untouched.
pub fn fail_run(workspace: &mut Workspace, run_id: &str, error_summary: &str) {
    let Some(index) = run_index(workspace, run_id) else {
        return;
    };
    let now = now_millis();
    let run = &mut workspace.agent_runs[index];
    run.status = RunStatus::Failed;
    run.completed_at = Some(now);
    run.duration_ms = Some(now.saturating_sub(run.started_at));
    run.error_summary = Some(redact(error_summary));
}

/// Events for a run, in sequence order.
pub fn events_for_run(workspace: &Workspace, run_id: &str) -> Vec<AgentEventRecord> {
    let mut events: Vec<AgentEventRecord> = workspace
        .agent_events
        .iter()
        .filter(|event| event.agent_run_id == run_id)
        .cloned()
        .collect();
    events.sort_by_key(|event| event.sequence);
    events
}

/// Forgets a project and everything hanging off it. Touches no project files.
pub fn forget_project(workspace: &mut Workspace, canonical_path: &str) {
    let Some(index) = project_index(workspace, canonical_path) else {
        return;
    };
    let project_id = workspace.projects.remove(index).id;

    let task_ids: Vec<String> = workspace
        .tasks
        .iter()
        .filter(|task| task.project_id == project_id)
        .map(|task| task.id.clone())
        .collect();

    workspace.tasks.retain(|task| task.project_id != project_id);
    workspace
        .workspace_configurations
        .retain(|configuration| configuration.project_id != project_id);
    workspace
        .plans
        .retain(|plan| !task_ids.contains(&plan.task_id));
    workspace
        .evidence
        .retain(|record| !task_ids.contains(&record.task_id));
    workspace
        .review_results
        .retain(|record| !task_ids.contains(&record.task_id));

    let run_ids: Vec<String> = workspace
        .agent_runs
        .iter()
        .filter(|run| task_ids.contains(&run.task_id))
        .map(|run| run.id.clone())
        .collect();
    workspace
        .agent_runs
        .retain(|run| !task_ids.contains(&run.task_id));
    workspace
        .agent_events
        .retain(|event| !run_ids.contains(&event.agent_run_id));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::ModelCatalog;
    use crate::classify::ModelTier;
    use crate::classify::{classify, route};
    use crate::limits::ContextLimits;
    use crate::plan;
    use crate::testutil::task_request;
    use crate::testutil::TempDir;

    /// Legacy paths that deliberately do not exist.
    fn no_legacy() -> LegacyFiles<'static> {
        LegacyFiles {
            task_state: Path::new("/does/not/exist/task-state.json"),
            recent_projects: Path::new("/does/not/exist/recent-projects.json"),
        }
    }

    fn plan_result(project: &Path, prompt: &str) -> PlanResult {
        let limits = ContextLimits::default();
        let context = crate::context::build(project, prompt, &limits);
        let classification = classify(prompt, &context);
        let decision = route(&classification, prompt, &context, &ModelCatalog::builtin());
        let request = task_request(&context.project_path, prompt, TaskStatus::Planned);
        let plan = plan::generate(&request, &context, &classification, &decision);

        PlanResult {
            task_request: request,
            context,
            classification,
            decision,
            plan,
        }
    }

    fn recent_entry(path: &str, name: &str, opened: u64) -> crate::store::RecentProject {
        crate::store::RecentProject {
            profile: crate::store::ProjectProfile {
                name: name.to_string(),
                path: path.to_string(),
                detection: crate::detect::ProjectDetectionResult {
                    is_git_repo: true,
                    languages: vec!["Rust".to_string()],
                    framework: Some("Tauri".to_string()),
                    is_empty: false,
                },
            },
            last_opened: opened,
        }
    }

    /// A workspace shaped like one written before provider-aware routing:
    /// no `selectedProviderId`, `estimatedContextSize` instead of the current
    /// name, bare-string affected areas, and `path`/`score` relevant files.
    fn legacy_workspace_json() -> String {
        serde_json::json!({
            "version": 2,
            "projects": [{
                "id": "prj_legacy_1",
                "canonicalPath": "/projects/legacy",
                "name": "legacy",
                "createdAt": 1_000_u64,
                "lastOpenedAt": 2_000_u64
            }],
            "tasks": [{
                "id": "task_legacy_1",
                "projectId": "prj_legacy_1",
                "prompt": "add a settings toggle",
                "status": "planned",
                "createdAt": 1_100_u64,
                "updatedAt": 2_100_u64
            }],
            "plans": [{
                "id": "plan_legacy_1",
                "taskId": "task_legacy_1",
                "createdAt": 2_200_u64,
                "classification": {
                    "complexity": "medium",
                    "confidence": 0.8,
                    "reasons": ["legacy reason"],
                    "estimatedAffectedFiles": 4,
                    "sensitiveAreas": [],
                    "touchesSensitiveArea": false
                },
                "modelDecision": {
                    "selectedTier": "balanced",
                    "complexity": "medium",
                    "reasons": ["legacy routing"],
                    "confidence": 0.8,
                    "estimatedContextSize": 4_321,
                    "fallbackTier": "advanced",
                    "upgradeConditions": ["legacy condition"]
                },
                "context": {
                    "projectPath": "/projects/legacy",
                    "projectName": "legacy",
                    "languages": ["Rust"],
                    "frameworks": ["Tauri"],
                    "isGitRepository": true,
                    "currentGitBranch": "main",
                    "hasUncommittedChanges": false,
                    "importantFiles": ["package.json"],
                    "limitedFileTree": [],
                    "treeTruncated": false,
                    "likelyBuildCommands": ["cargo build"],
                    "likelyTestCommands": ["cargo test"],
                    "relevantFiles": [{
                        "path": "src/settings.rs",
                        "reasons": ["Filename matches your request"],
                        "score": 9,
                        "sizeBytes": 1_234
                    }],
                    "contextWarnings": [],
                    "totalEntriesScanned": 42,
                    "isLargeProject": false,
                    "relevanceConfidenceLow": false
                },
                "plan": {
                    "id": "plan_legacy_1",
                    "taskRequestId": "task_legacy_1",
                    "summary": "A legacy plan.",
                    "assumptions": ["legacy assumption"],
                    "likelyAffectedAreas": ["src/settings.rs", "README.md"],
                    "implementationSteps": [{
                        "order": 1, "title": "Do the thing", "detail": "…", "area": "Planning"
                    }],
                    "acceptanceCriteria": [{
                        "id": "AC-1", "statement": "It works measurably.", "howToVerify": "Check it."
                    }],
                    "risks": [{
                        "id": "R-1", "description": "legacy risk", "severity": "low", "mitigation": "review"
                    }],
                    "verificationStrategy": ["run the checks"],
                    "selectedModelTier": "balanced",
                    "generatedAt": 2_200_u64,
                    "changedFiles": [],
                    "notices": ["No files were changed."],
                    "isMock": true
                }
            }],
            "agentRuns": [],
            "agentEvents": [],
            "evidence": [],
            "reviewResults": []
        })
        .to_string()
    }

    fn load_legacy_fixture(dir: &Path) -> (PathBuf, Workspace) {
        let file = dir.join("workspace.json");
        fs::write(&file, legacy_workspace_json()).unwrap();
        let workspace = load(&file, no_legacy());
        (file, workspace)
    }

    #[test]
    fn a_pre_provider_workspace_still_loads() {
        let dir = TempDir::new("ws-legacy-load");
        let (_, workspace) = load_legacy_fixture(dir.path());

        assert!(!workspace.read_only, "the legacy workspace was rejected");
        assert!(workspace.migration_warnings.is_empty());
        assert_eq!(workspace.projects.len(), 1);
        assert_eq!(workspace.tasks.len(), 1);
        assert_eq!(workspace.plans.len(), 1);
        assert!(workspace.auto_permissions);
    }

    #[test]
    fn a_new_workspace_starts_terminal_providers_in_auto_mode() {
        assert!(Workspace::default().auto_permissions);
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn upgrading_enables_auto_for_existing_terminal_sessions() {
        let dir = TempDir::new("ws-auto-default");
        let file = dir.path().join("workspace.json");
        let mut stored = Workspace::default();
        stored.version = 20;
        stored.auto_permissions = false;
        fs::write(&file, serde_json::to_string(&stored).unwrap()).unwrap();

        let migrated = load(&file, no_legacy());

        assert!(migrated.auto_permissions);
        assert_eq!(migrated.version, WORKSPACE_VERSION);
        assert!(migrated.migrated);
    }

    #[test]
    fn a_legacy_decision_derives_its_provider_and_model_from_the_tier() {
        let dir = TempDir::new("ws-legacy-decision");
        let (_, workspace) = load_legacy_fixture(dir.path());
        let decision = &workspace.plans[0].model_decision;

        assert_eq!(decision.selected_provider_id, "mock");
        assert_eq!(decision.selected_model_id, "mock-balanced");
        assert_eq!(decision.selected_tier, ModelTier::Balanced);
        // Nothing was defaulted to an empty id.
        assert!(!decision.selected_provider_id.is_empty());
        assert!(!decision.selected_model_id.is_empty());
    }

    #[test]
    fn a_legacy_decision_derives_its_fallback_from_the_fallback_tier() {
        let dir = TempDir::new("ws-legacy-fallback");
        let (_, workspace) = load_legacy_fixture(dir.path());
        let decision = &workspace.plans[0].model_decision;

        assert_eq!(decision.fallback_tier, ModelTier::Advanced);
        assert_eq!(decision.fallback_provider_id.as_deref(), Some("mock"));
        assert_eq!(decision.fallback_model_id.as_deref(), Some("mock-advanced"));
    }

    #[test]
    fn every_tier_maps_to_its_mock_model_when_migrated() {
        for (tier, expected) in [
            ("economy", "mock-economy"),
            ("balanced", "mock-balanced"),
            ("advanced", "mock-advanced"),
        ] {
            let stored = serde_json::json!({
                "selectedTier": tier,
                "complexity": "low",
                "reasons": [],
                "confidence": 0.9,
                "estimatedContextSize": 10,
                "fallbackTier": tier,
                "upgradeConditions": []
            });

            let decision: ModelDecision = serde_json::from_value(stored).unwrap();

            assert_eq!(decision.selected_model_id, expected);
            assert_eq!(decision.selected_provider_id, "mock");
        }
    }

    #[test]
    fn legacy_plans_keep_their_records_timestamps_and_ids() {
        let dir = TempDir::new("ws-legacy-preserve");
        let (_, workspace) = load_legacy_fixture(dir.path());

        let project = &workspace.projects[0];
        assert_eq!(project.id, "prj_legacy_1");
        assert_eq!(project.created_at, 1_000);
        assert_eq!(project.last_opened_at, 2_000);

        let task = &workspace.tasks[0];
        assert_eq!(task.id, "task_legacy_1");
        assert_eq!(task.created_at, 1_100);
        assert_eq!(task.updated_at, 2_100);

        let plan = &workspace.plans[0];
        assert_eq!(plan.id, "plan_legacy_1");
        assert_eq!(plan.created_at, 2_200);
        assert_eq!(plan.plan.generated_at, 2_200);
        assert_eq!(plan.classification.estimated_affected_files, 4);
        assert_eq!(
            plan.model_decision.estimated_complete_context_characters,
            4_321
        );

        // The old relevant-file and affected-area shapes survived.
        assert_eq!(
            plan.context.relevant_files[0].relative_path,
            "src/settings.rs"
        );
        assert_eq!(plan.context.relevant_files[0].relevance_score, 9);
        assert_eq!(plan.plan.likely_affected_areas[0].path, "src/settings.rs");
        assert!(!plan.plan.likely_affected_areas[0].reason.is_empty());
    }

    #[test]
    fn a_legacy_plan_without_runs_still_opens() {
        let dir = TempDir::new("ws-legacy-noruns");
        let (_, workspace) = load_legacy_fixture(dir.path());

        assert!(workspace.agent_runs.is_empty());
        let state = project_state(&workspace, "/projects/legacy");
        let plan = state.latest_plan.expect("the legacy plan");

        assert_eq!(plan.plan.id, "plan_legacy_1");
        assert_eq!(plan.decision.selected_model_id, "mock-balanced");
        assert!(workspace.plans[0].planner_run_id.is_none());
    }

    #[test]
    fn migrating_a_legacy_workspace_backs_up_the_original_once() {
        let dir = TempDir::new("ws-legacy-backup");
        let (file, mut workspace) = load_legacy_fixture(dir.path());
        let original = fs::read_to_string(&file).unwrap();

        assert!(workspace.migrated, "the legacy workspace was not migrated");
        persist_migration(&file, &mut workspace).unwrap();

        let backup = backup_path(&file);
        assert!(backup.is_file(), "no backup was written");
        assert_eq!(fs::read_to_string(&backup).unwrap(), original);
        assert!(!workspace.migrated);

        // The migrated file now parses on its own, and a second migration does
        // not overwrite the first backup.
        let reloaded = load(&file, no_legacy());
        assert!(!reloaded.read_only);
        assert!(!reloaded.migrated, "migration repeated");
        assert_eq!(
            reloaded.plans[0].model_decision.selected_model_id,
            "mock-balanced"
        );
        assert_eq!(fs::read_to_string(&backup).unwrap(), original);
    }

    #[test]
    fn a_failed_migration_leaves_the_original_untouched() {
        let dir = TempDir::new("ws-legacy-failed");
        let file = dir.path().join("workspace.json");
        fs::write(&file, "{ not a workspace").unwrap();
        let original = fs::read_to_string(&file).unwrap();

        let mut workspace = load(&file, no_legacy());

        assert!(workspace.read_only);
        // Persisting is a no-op, saving is refused, no backup is written.
        assert!(persist_migration(&file, &mut workspace).is_ok());
        assert!(save(&file, &workspace).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), original);
        assert!(!backup_path(&file).exists());
        assert!(!dir.path().join("workspace.json.tmp").exists());
    }

    #[test]
    fn a_workspace_file_that_is_not_utf8_is_guarded_like_any_other_corruption() {
        let dir = TempDir::new("ws-non-utf8");
        let file = dir.path().join("workspace.json");
        // A half-written file after a crash: bytes that are not valid UTF-8, so
        // the read itself fails before any parse can.
        fs::write(&file, [0xff, 0xfe, 0x00, 0x01, 0x80, 0x90]).unwrap();
        let original = fs::read(&file).unwrap();

        let mut workspace = load(&file, no_legacy());

        assert!(workspace.read_only, "the unreadable file was not guarded");
        assert_eq!(workspace.migration_warnings.len(), 1);
        // Saving is refused and the bytes on disk are untouched.
        assert!(persist_migration(&file, &mut workspace).is_ok());
        assert!(save(&file, &workspace).is_err());
        assert_eq!(fs::read(&file).unwrap(), original);
        assert!(!backup_path(&file).exists());
    }

    #[test]
    fn a_legacy_file_that_is_not_utf8_is_warned_about_rather_than_marked_imported() {
        let dir = TempDir::new("legacy-non-utf8");
        let file = dir.path().join("workspace.json");
        let task_state = dir.path().join("task-state.json");
        fs::write(&task_state, [0xff, 0xfe, 0x00, 0x01, 0x80, 0x90]).unwrap();

        let workspace = load(
            &file,
            LegacyFiles {
                task_state: &task_state,
                recent_projects: Path::new("/does/not/exist/recent-projects.json"),
            },
        );

        assert!(
            workspace
                .migration_warnings
                .iter()
                .any(|warning| warning.contains("task-state.json could not be read")),
            "the unreadable legacy file was treated as absent"
        );
        // The flag is what makes this permanent: set once, the import is never
        // retried, so a file that was never read must not set it.
        assert!(!workspace.imported_legacy_task_state);
        // A genuinely absent file is still not a failure.
        assert!(workspace.imported_legacy_projects);
    }

    #[test]
    fn a_plan_skipped_by_an_earlier_failed_import_is_recovered() {
        let project = TempDir::new("ws-recover-project");
        let result = plan_result(project.path(), "add a settings toggle");
        let path = result.context.project_path.clone();

        let dir = TempDir::new("ws-recover");
        let workspace_file = dir.path().join("workspace.json");
        let task_state_file = dir.path().join("task-state.json");

        // What a failed import left behind: the project and a fresh draft, no
        // plan, and both import flags already set.
        let mut damaged = Workspace {
            version: 2,
            imported_legacy_task_state: true,
            imported_legacy_projects: true,
            ..Workspace::default()
        };
        upsert_task(
            &mut damaged,
            &path,
            "recovered",
            "a newer draft".to_string(),
            TaskStatus::Draft,
        );
        let kept_task_id = damaged.tasks[0].id.clone();
        let kept_project_id = damaged.projects[0].id.clone();
        save(&workspace_file, &damaged).unwrap();

        let mut legacy = LegacyState::new();
        legacy.insert(
            path.clone(),
            ProjectTaskState {
                draft: Some(result.task_request.clone()),
                latest_plan: Some(result.clone()),
            },
        );
        fs::write(&task_state_file, serde_json::to_string(&legacy).unwrap()).unwrap();

        let recovered = load(
            &workspace_file,
            LegacyFiles {
                task_state: &task_state_file,
                recent_projects: Path::new("/does/not/exist.json"),
            },
        );

        // The newer draft and the stable ids survive; the plan comes back.
        assert_eq!(recovered.projects.len(), 1);
        assert_eq!(recovered.projects[0].id, kept_project_id);
        assert_eq!(recovered.tasks.len(), 1);
        assert_eq!(recovered.tasks[0].id, kept_task_id);
        assert_eq!(recovered.tasks[0].prompt, "a newer draft");
        assert_eq!(recovered.plans.len(), 1);
        assert_eq!(recovered.plans[0].plan.id, result.plan.id);

        let state = project_state(&recovered, &path);
        assert_eq!(
            state.draft.map(|task| task.prompt),
            Some("a newer draft".to_string())
        );
        assert!(
            state.latest_plan.is_some(),
            "the recovered plan is not visible"
        );

        // Running again does not duplicate it.
        let mut persisted = recovered;
        persist_migration(&workspace_file, &mut persisted).unwrap();
        let again = load(
            &workspace_file,
            LegacyFiles {
                task_state: &task_state_file,
                recent_projects: Path::new("/does/not/exist.json"),
            },
        );
        assert_eq!(again.plans.len(), 1);
        assert_eq!(again.tasks.len(), 1);
        assert!(!again.migrated);
    }

    #[test]
    fn recent_projects_are_migrated_into_the_workspace() {
        let dir = TempDir::new("ws-recent-migrate");
        let workspace_file = dir.path().join("workspace.json");
        let recent_file = dir.path().join("recent-projects.json");
        fs::write(
            &recent_file,
            serde_json::to_string(&vec![
                recent_entry("/projects/alpha", "alpha", 1_000),
                recent_entry("/projects/beta", "beta", 2_000),
            ])
            .unwrap(),
        )
        .unwrap();

        let workspace = load(
            &workspace_file,
            LegacyFiles {
                task_state: Path::new("/does/not/exist.json"),
                recent_projects: &recent_file,
            },
        );

        assert_eq!(workspace.version, WORKSPACE_VERSION);
        assert_eq!(workspace.projects.len(), 2);
        let alpha = workspace
            .projects
            .iter()
            .find(|project| project.canonical_path == "/projects/alpha")
            .expect("alpha");
        assert_eq!(alpha.last_opened_at, 1_000);
        assert_eq!(alpha.languages, vec!["Rust".to_string()]);
        assert!(alpha.is_git_repository);
    }

    #[test]
    fn migration_keeps_the_existing_project_id_for_a_known_path() {
        let dir = TempDir::new("ws-recent-stable-id");
        let workspace_file = dir.path().join("workspace.json");
        let recent_file = dir.path().join("recent-projects.json");

        let mut workspace = Workspace {
            imported_legacy_task_state: true,
            ..Workspace::default()
        };
        upsert_task(
            &mut workspace,
            "/projects/alpha",
            "alpha",
            "keep this draft".to_string(),
            TaskStatus::Draft,
        );
        let original_id = workspace.projects[0].id.clone();
        save(&workspace_file, &workspace).unwrap();

        fs::write(
            &recent_file,
            serde_json::to_string(&vec![recent_entry("/projects/alpha", "alpha", 9_000)]).unwrap(),
        )
        .unwrap();

        let migrated = load(
            &workspace_file,
            LegacyFiles {
                task_state: Path::new("/does/not/exist.json"),
                recent_projects: &recent_file,
            },
        );

        assert_eq!(migrated.projects.len(), 1);
        assert_eq!(migrated.projects[0].id, original_id);
        assert_eq!(
            project_state(&migrated, "/projects/alpha")
                .draft
                .map(|task| task.prompt),
            Some("keep this draft".to_string())
        );
    }

    #[test]
    fn a_corrupt_workspace_is_never_replaced_by_a_blank_one() {
        let dir = TempDir::new("ws-corrupt");
        let workspace_file = dir.path().join("workspace.json");
        fs::write(&workspace_file, "not json at all").unwrap();

        let workspace = load(&workspace_file, no_legacy());

        assert!(workspace.read_only);
        assert!(workspace
            .migration_warnings
            .iter()
            .any(|warning| warning.contains("could not be read")));
        assert!(save(&workspace_file, &workspace).is_err());
        assert_eq!(
            fs::read_to_string(&workspace_file).unwrap(),
            "not json at all"
        );
    }

    #[test]
    fn a_missing_workspace_and_missing_legacy_file_start_empty() {
        let dir = TempDir::new("ws-empty");

        let workspace = load(
            &dir.path().join("workspace.json"),
            LegacyFiles {
                task_state: &dir.path().join("old.json"),
                recent_projects: &dir.path().join("old-recent.json"),
            },
        );

        assert_eq!(workspace.version, WORKSPACE_VERSION);
        assert!(workspace.projects.is_empty());
        assert!(workspace.workspace_configurations.is_empty());
        assert!(workspace.agent_runs.is_empty());
        assert!(workspace.agent_conversations.is_empty());
        assert!(workspace.agent_conversation_messages.is_empty());
        assert!(workspace.manager_conversations.is_empty());
        assert!(!workspace.read_only);
        assert!(workspace.migration_warnings.is_empty());
    }

    /// Reads exactly what is on disk. `load` is deliberately not used here:
    /// it also runs legacy imports and migrations, so it cannot tell "the
    /// durable copy was replaced" apart from "loading changed the value".
    fn stored(file: &Path) -> Workspace {
        serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap()
    }

    #[test]
    fn a_staged_workspace_is_parseable_without_replacing_the_durable_copy() {
        let dir = TempDir::new("ws-staged");
        let file = dir.path().join("workspace.json");
        let original = Workspace::default();
        save(&file, &original).unwrap();
        let durable = fs::read_to_string(&file).unwrap();

        let mut replacement = original.clone();
        replacement.imported_legacy_task_state = true;
        let staged = stage_save(&file, &replacement).unwrap();

        // The whole point of staging: the replacement is already written and
        // already known to parse, while the durable copy is still the old one.
        let temporary = staged.temporary_path().to_path_buf();
        assert!(temporary.is_file());
        assert!(stored(&temporary).imported_legacy_task_state);
        assert_eq!(fs::read_to_string(&file).unwrap(), durable);
        assert!(!stored(&file).imported_legacy_task_state);

        staged.commit().unwrap();
        assert!(stored(&file).imported_legacy_task_state);
        assert!(
            !temporary.exists(),
            "the temporary file outlived the commit"
        );
    }

    #[test]
    fn dropping_a_staged_workspace_keeps_the_original_and_removes_the_temporary() {
        let dir = TempDir::new("ws-staged-drop");
        let file = dir.path().join("workspace.json");
        let original = Workspace::default();
        save(&file, &original).unwrap();
        let durable = fs::read_to_string(&file).unwrap();

        let mut replacement = original.clone();
        replacement.imported_legacy_task_state = true;
        let temporary = {
            let staged = stage_save(&file, &replacement).unwrap();
            staged.temporary_path().to_path_buf()
        };

        // An abandoned preflight leaves nothing behind: no temporary file, and
        // a durable workspace byte-for-byte identical to the one it staged over.
        assert!(!temporary.exists());
        assert_eq!(fs::read_to_string(&file).unwrap(), durable);
        assert!(!stored(&file).imported_legacy_task_state);
    }

    #[test]
    fn a_draft_survives_a_save_and_reload() {
        let dir = TempDir::new("ws-roundtrip");
        let file = dir.path().join("workspace.json");
        let mut workspace = Workspace::default();

        let request = upsert_task(
            &mut workspace,
            "/projects/alpha",
            "alpha",
            "add a settings toggle".to_string(),
            TaskStatus::Draft,
        );
        save(&file, &workspace).unwrap();

        let reloaded = load(&file, no_legacy());
        let state = project_state(&reloaded, "/projects/alpha");

        assert_eq!(
            state.draft.as_ref().map(|task| task.id.clone()),
            Some(request.id)
        );
        assert_eq!(
            state.draft.map(|task| task.prompt),
            Some("add a settings toggle".to_string())
        );
    }

    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn provider_accounts_and_the_active_choice_survive_a_restart() {
        let dir = TempDir::new("ws-provider-accounts-roundtrip");
        let file = dir.path().join("workspace.json");
        let mut workspace = Workspace::default();
        workspace.provider_accounts = vec![
            crate::accounts::ProviderAccount {
                id: "acc_codex_work".to_string(),
                agent_id: crate::agents::AGENT_CODEX_CLI.to_string(),
                label: "Work".to_string(),
                active: false,
                created_at: 1_000,
            },
            crate::accounts::ProviderAccount {
                id: "acc_codex_personal".to_string(),
                agent_id: crate::agents::AGENT_CODEX_CLI.to_string(),
                label: "Personal".to_string(),
                active: true,
                created_at: 2_000,
            },
        ];

        save(&file, &workspace).unwrap();
        drop(workspace);
        let reloaded = load(&file, no_legacy());

        assert_eq!(reloaded.provider_accounts.len(), 2);
        assert_eq!(reloaded.provider_accounts[0].label, "Work");
        assert_eq!(reloaded.provider_accounts[1].id, "acc_codex_personal");
        assert!(reloaded.provider_accounts[1].active);
    }

    #[test]
    fn editing_a_draft_keeps_one_task_per_project() {
        let mut workspace = Workspace::default();

        let first = upsert_task(
            &mut workspace,
            "/projects/alpha",
            "alpha",
            "first".to_string(),
            TaskStatus::Draft,
        );
        let second = upsert_task(
            &mut workspace,
            "/projects/alpha",
            "alpha",
            "second".to_string(),
            TaskStatus::Draft,
        );

        assert_eq!(workspace.tasks.len(), 1);
        assert_eq!(workspace.projects.len(), 1);
        assert_eq!(first.id, second.id);
        assert_eq!(second.prompt, "second");
    }

    #[test]
    fn projects_keep_separate_drafts() {
        let mut workspace = Workspace::default();
        upsert_task(
            &mut workspace,
            "/projects/alpha",
            "alpha",
            "alpha draft".to_string(),
            TaskStatus::Draft,
        );
        upsert_task(
            &mut workspace,
            "/projects/beta",
            "beta",
            "beta draft".to_string(),
            TaskStatus::Draft,
        );

        assert_eq!(
            project_state(&workspace, "/projects/alpha")
                .draft
                .map(|task| task.prompt),
            Some("alpha draft".to_string())
        );
        assert_eq!(
            project_state(&workspace, "/projects/beta")
                .draft
                .map(|task| task.prompt),
            Some("beta draft".to_string())
        );
        assert_eq!(project_state(&workspace, "/projects/gamma").draft, None);
    }

    #[test]
    fn a_recorded_plan_comes_back_through_the_compatibility_view() {
        let project = TempDir::new("ws-plan-project");
        fs::write(project.path().join("package.json"), r#"{"scripts":{}}"#).unwrap();
        let result = plan_result(project.path(), "add a settings toggle");

        let dir = TempDir::new("ws-plan");
        let file = dir.path().join("workspace.json");
        let mut workspace = Workspace::default();
        let request = upsert_task(
            &mut workspace,
            &result.context.project_path,
            "project",
            result.task_request.prompt.clone(),
            TaskStatus::Planned,
        );
        record_plan(
            &mut workspace,
            &request.id,
            None,
            result.context.clone(),
            result.classification.clone(),
            result.decision.clone(),
            result.plan.clone(),
        );
        save(&file, &workspace).unwrap();

        let reloaded = load(&file, no_legacy());
        let state = project_state(&reloaded, &result.context.project_path);
        let stored = state.latest_plan.expect("a stored plan");

        assert_eq!(stored.plan, result.plan);
        assert!(stored.plan.changed_files.is_empty());
        assert_eq!(stored.context.project_path, result.context.project_path);
    }

    #[test]
    fn replanning_replaces_the_previous_plan() {
        let project = TempDir::new("ws-replan-project");
        let first = plan_result(project.path(), "add a settings toggle");
        let second = plan_result(project.path(), "rename the submit label");

        let mut workspace = Workspace::default();
        let request = upsert_task(
            &mut workspace,
            &first.context.project_path,
            "project",
            first.task_request.prompt.clone(),
            TaskStatus::Planned,
        );
        record_plan(
            &mut workspace,
            &request.id,
            None,
            first.context,
            first.classification,
            first.decision,
            first.plan,
        );
        record_plan(
            &mut workspace,
            &request.id,
            None,
            second.context,
            second.classification,
            second.decision,
            second.plan.clone(),
        );

        assert_eq!(workspace.plans.len(), 1);
        assert_eq!(workspace.plans[0].plan.id, second.plan.id);
    }

    #[test]
    fn legacy_task_state_is_migrated_without_losing_drafts_or_plans() {
        let project = TempDir::new("ws-migrate-project");
        fs::write(project.path().join("package.json"), r#"{"scripts":{}}"#).unwrap();
        let result = plan_result(project.path(), "add a settings toggle");

        let dir = TempDir::new("ws-migrate");
        let workspace_file = dir.path().join("workspace.json");
        let legacy_file = dir.path().join("task-state.json");

        let mut legacy = LegacyState::new();
        legacy.insert(
            result.context.project_path.clone(),
            ProjectTaskState {
                draft: Some(result.task_request.clone()),
                latest_plan: Some(result.clone()),
            },
        );
        legacy.insert(
            "/projects/draft-only".to_string(),
            ProjectTaskState {
                draft: Some(task_request(
                    "/projects/draft-only",
                    "just a draft",
                    TaskStatus::Draft,
                )),
                latest_plan: None,
            },
        );
        fs::write(&legacy_file, serde_json::to_string(&legacy).unwrap()).unwrap();

        let migrated = load(
            &workspace_file,
            LegacyFiles {
                task_state: &legacy_file,
                recent_projects: &dir.path().join("no-recent.json"),
            },
        );

        assert_eq!(migrated.version, WORKSPACE_VERSION);
        assert_eq!(migrated.projects.len(), 2);
        assert_eq!(migrated.tasks.len(), 2);
        assert_eq!(migrated.plans.len(), 1);

        let planned = project_state(&migrated, &result.context.project_path);
        assert_eq!(
            planned.draft.map(|task| task.prompt),
            Some(result.task_request.prompt.clone())
        );
        assert_eq!(
            planned.latest_plan.map(|stored| stored.plan.id),
            Some(result.plan.id)
        );

        let draft_only = project_state(&migrated, "/projects/draft-only");
        assert_eq!(
            draft_only.draft.map(|task| task.prompt),
            Some("just a draft".to_string())
        );
        assert!(draft_only.latest_plan.is_none());
    }

    #[test]
    fn a_legacy_project_joins_an_existing_workspace_exactly_once() {
        let dir = TempDir::new("ws-no-remigrate");
        let workspace_file = dir.path().join("workspace.json");
        let legacy_file = dir.path().join("recent-projects.json");

        let mut workspace = Workspace::default();
        upsert_task(
            &mut workspace,
            "/projects/current",
            "current",
            "current draft".to_string(),
            TaskStatus::Draft,
        );
        let current_id = workspace.projects[0].id.clone();
        save(&workspace_file, &workspace).unwrap();

        fs::write(
            &legacy_file,
            serde_json::to_string(&vec![recent_entry("/projects/old", "old", 1_000)]).unwrap(),
        )
        .unwrap();

        let first = load(
            &workspace_file,
            LegacyFiles {
                task_state: Path::new("/does/not/exist.json"),
                recent_projects: &legacy_file,
            },
        );
        save(&workspace_file, &first).unwrap();
        let second = load(
            &workspace_file,
            LegacyFiles {
                task_state: Path::new("/does/not/exist.json"),
                recent_projects: &legacy_file,
            },
        );

        // Nothing was replaced, and the legacy project arrived only once.
        assert_eq!(second.projects.len(), 2);
        assert_eq!(first.projects.len(), 2);
        assert!(second
            .projects
            .iter()
            .any(|project| project.id == current_id));
        assert_eq!(
            project_state(&second, "/projects/current")
                .draft
                .map(|task| task.prompt),
            Some("current draft".to_string())
        );
        assert!(!second.migrated, "migration repeated on the second launch");
    }

    #[test]
    fn a_corrupt_legacy_file_produces_a_visible_warning() {
        let dir = TempDir::new("ws-corrupt-legacy");
        let workspace_file = dir.path().join("workspace.json");
        let recent_file = dir.path().join("recent-projects.json");
        fs::write(&recent_file, "{ not json").unwrap();

        let workspace = load(
            &workspace_file,
            LegacyFiles {
                task_state: Path::new("/does/not/exist.json"),
                recent_projects: &recent_file,
            },
        );

        assert!(workspace.projects.is_empty());
        assert!(workspace
            .migration_warnings
            .iter()
            .any(|warning| warning.contains("recent-projects.json")));
        assert!(recent_file.is_file(), "the corrupt file was deleted");
    }

    #[test]
    fn removing_a_project_cascades_through_every_table() {
        let project = TempDir::new("ws-cascade-project");
        let result = plan_result(project.path(), "add a settings toggle");
        let path = result.context.project_path.clone();

        let mut workspace = Workspace::default();
        let project_id = touch_project(&mut workspace, &path, "cascade", None);
        let task = upsert_task(
            &mut workspace,
            &path,
            "cascade",
            "add a settings toggle".to_string(),
            TaskStatus::Planned,
        );
        record_plan(
            &mut workspace,
            &task.id,
            None,
            result.context.clone(),
            result.classification,
            result.decision,
            result.plan,
        );
        let run = start_run(
            &mut workspace,
            &project_id,
            &task.id,
            AgentRole::Planner,
            Some(ModelTier::Balanced),
            "mock",
            "mock-balanced",
            None,
            RunOwnership::default(),
        );
        append_event(
            &mut workspace,
            &run,
            "run_created",
            "created",
            serde_json::json!({}),
        );
        workspace.evidence.push(EvidenceRecord {
            id: "ev1".to_string(),
            task_id: task.id.clone(),
            agent_run_id: Some(run.id.clone()),
            evidence_type: "test".to_string(),
            status: "pending".to_string(),
            summary: "reserved".to_string(),
            created_at: 1,
        });
        workspace.review_results.push(ReviewResultRecord {
            id: "rv1".to_string(),
            task_id: task.id.clone(),
            reviewer_run_id: Some(run.id.clone()),
            status: "pending".to_string(),
            findings: Vec::new(),
            created_at: 1,
        });

        forget_project(&mut workspace, &path);

        assert!(workspace.projects.is_empty());
        assert!(workspace.tasks.is_empty());
        assert!(workspace.plans.is_empty());
        assert!(workspace.agent_runs.is_empty());
        assert!(workspace.agent_events.is_empty());
        assert!(workspace.evidence.is_empty());
        assert!(workspace.review_results.is_empty());
        // The folder on disk is untouched.
        assert!(project.path().is_dir());
    }

    #[test]
    fn opening_a_project_records_when_it_was_last_opened() {
        let mut workspace = Workspace::default();

        let id = touch_project(&mut workspace, "/projects/alpha", "alpha", None);
        let created = workspace.projects[0].created_at;
        workspace.projects[0].last_opened_at = 0;
        let again = touch_project(&mut workspace, "/projects/alpha", "alpha", None);

        assert_eq!(id, again);
        assert_eq!(workspace.projects.len(), 1);
        assert_eq!(workspace.projects[0].created_at, created);
        assert!(workspace.projects[0].last_opened_at > 0);
    }

    /* --- what agents claimed, and what was checked --- */

    #[test]
    fn a_workspace_written_before_verification_existed_still_loads() {
        let dir = TempDir::new("ws-v8");
        let file = dir.path().join("workspace.json");
        // A version-8 file: everything the Manager had, and no verification.
        let stored = serde_json::json!({
            "version": 8,
            "projects": [], "tasks": [], "plans": [],
            "agentRuns": [], "agentEvents": [], "evidence": [], "reviewResults": []
        });
        fs::write(&file, stored.to_string()).unwrap();

        let workspace = load(&file, no_legacy());

        assert!(!workspace.read_only);
        assert_eq!(workspace.version, WORKSPACE_VERSION);
        // Nothing is retroactively verified.
        assert!(workspace.agent_completion_reports.is_empty());
        assert!(workspace.verification_results.is_empty());
    }

    #[test]
    fn v15_removes_only_legacy_transport_diagnostics() {
        let dir = TempDir::new("ws-v15-transport");
        let file = dir.path().join("workspace.json");
        let message = |id: &str, subject: &str| crate::swarm::AgentMessage {
            id: id.into(),
            swarm_id: "s1".into(),
            sender_agent_id: None,
            user_origin: false,
            recipient_agent_ids: Vec::new(),
            message_type: crate::swarm::AgentMessageType::StatusUpdate,
            subject: subject.into(),
            content: "stored content".into(),
            related_task_ids: Vec::new(),
            related_criterion_ids: Vec::new(),
            priority: crate::swarm::MessagePriority::Normal,
            created_at: 1,
            acknowledged_at: None,
            version: 1,
            content_hash: id.into(),
            hop_count: 0,
            delivery_state: "recorded".into(),
            delivered_recipient_ids: Vec::new(),
        };
        let mut stored = Workspace {
            version: 14,
            ..Workspace::default()
        };
        stored
            .swarm_messages
            .push(message("legacy", "builder-1 sent something unreadable"));
        stored
            .swarm_messages
            .push(message("real", "Coordination paused"));
        save(&file, &stored).unwrap();

        let migrated = load(&file, no_legacy());
        assert_eq!(migrated.version, WORKSPACE_VERSION);
        assert_eq!(migrated.swarm_messages.len(), 1);
        assert_eq!(migrated.swarm_messages[0].id, "real");
    }

    #[test]
    fn a_claim_and_a_check_are_kept_apart_and_survive_a_reload() {
        let dir = TempDir::new("ws-outcome");
        let file = dir.path().join("workspace.json");
        let mut workspace = Workspace::default();

        workspace
            .agent_completion_reports
            .push(crate::verify::parse_completion_report(
                "req_1",
                "req_1_t0",
                1,
                "Files changed:\n- src/app.tsx\n",
                false,
            ));
        workspace
            .verification_results
            .push(crate::verify::VerificationResult {
                id: "vrf_1".to_string(),
                manager_request_id: "req_1".to_string(),
                assignment_id: "req_1_t0".to_string(),
                criterion_id: "c1".to_string(),
                verification_type: crate::verify::VerificationType::TestCommand,
                command: "cargo test".to_string(),
                status: crate::verify::VerificationStatus::Failed,
                summary: "`cargo test` failed with exit code 101.".to_string(),
                evidence_reference: "1 test failed".to_string(),
                source: crate::verify::VerificationSource::ProofStack,
                note: None,
                started_at: 1,
                finished_at: Some(2),
            });
        save(&file, &workspace).unwrap();

        let reloaded = load(&file, no_legacy());
        let (report, results) = assignment_outcome(&reloaded, "req_1_t0");

        // The agent claimed it changed a file, and the check still says no.
        assert_eq!(
            report.map(|entry| entry.status),
            Some(crate::verify::ReportStatus::Claimed)
        );
        assert_eq!(results.len(), 1);
        assert_eq!(
            crate::verify::verdict(&results.into_iter().cloned().collect::<Vec<_>>()),
            crate::verify::CompletionVerdict::VerificationFailed
        );
        // An assignment nobody checked has nothing.
        assert!(assignment_outcome(&reloaded, "req_1_t9").0.is_none());
    }
}
