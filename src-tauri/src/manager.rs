//! The Manager: how many agents a request is actually worth, what each one is
//! responsible for, which runtime and model it should get, and the exact prompt
//! it will be sent.
//!
//! Every decision here is deterministic and made from the request text plus the
//! read-only project context — no model is called to plan the work, so nothing
//! in this file can spend the user's account. Reasoning is never stored: a
//! decision keeps the short operational sentences that justify it and nothing
//! else.
//!
//! The bias throughout is towards fewer agents. Capacity is a ceiling, never a
//! target, and a rejected agent is recorded with why it was rejected so the
//! smallest-useful-team claim can be checked rather than believed.

use crate::classify::{ModelTier, TaskClassification, TaskComplexity, LOW_SIGNALS};
use crate::context::ProjectContext;
use crate::models::{model_for_tier, ReasoningLevel};
use crate::runtime::{RuntimeDetection, RuntimeReadiness, RUNTIME_CLAUDE_CODE, RUNTIME_CODEX_CLI};
use crate::store::now_millis;
use crate::workspaces::WorkspaceConfiguration;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/* --- request --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagerRequestStatus {
    Draft,
    Analyzing,
    Proposed,
    Approved,
    Dispatching,
    Running,
    PartiallyCompleted,
    Blocked,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BudgetPreference {
    /// Fewer agents, cheaper tiers, less parallelism.
    Economical,
    #[default]
    Balanced,
    /// Stronger tiers and independent review wherever it is justified.
    Thorough,
}

/// What the user constrains before the Manager decides anything. Every field is
/// optional: an empty constraint set is the ordinary case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ManagerConstraints {
    /// Paths or areas no agent may change. Copied into every prompt.
    pub protected_paths: Vec<String>,
    pub preferred_runtime_ids: Vec<String>,
    /// `Some(true)` forces an independent reviewer, `Some(false)` forbids one.
    pub require_independent_review: Option<bool>,
    pub require_tests: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerRequest {
    pub id: String,
    pub workspace_configuration_id: String,
    pub project_id: String,
    pub user_request: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub status: ManagerRequestStatus,
    #[serde(default)]
    pub constraints: ManagerConstraints,
    /// The user's own ceiling, when they set one.
    #[serde(default)]
    pub maximum_agents: Option<usize>,
    #[serde(default)]
    pub user_budget_preference: BudgetPreference,
    /// Set only when the user accepted that several writable agents will share
    /// one folder. Never defaulted to true.
    #[serde(default)]
    pub shared_folder_acknowledged: bool,
    #[serde(default)]
    pub approved_at: Option<u64>,
}

/* --- roles --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagerRole {
    /// Runs a direct squad: decomposes the mission and assigns it out. Only a
    /// Coordinator may send an `Assignment` or a `CoordinatorDirective`.
    Coordinator,
    Planner,
    Researcher,
    /// Researches for a squad and posts what it found. Reads only, like a
    /// Researcher, but reports to its Coordinator rather than to a plan.
    Scout,
    FrontendBuilder,
    BackendBuilder,
    GeneralBuilder,
    Tester,
    Reviewer,
    SecurityReviewer,
    IntegrationAgent,
}

impl ManagerRole {
    pub fn label(self) -> &'static str {
        match self {
            ManagerRole::Coordinator => "Coordinator",
            ManagerRole::Planner => "Planner",
            ManagerRole::Researcher => "Researcher",
            ManagerRole::Scout => "Scout",
            ManagerRole::FrontendBuilder => "Frontend builder",
            ManagerRole::BackendBuilder => "Backend builder",
            ManagerRole::GeneralBuilder => "Builder",
            ManagerRole::Tester => "Tester",
            ManagerRole::Reviewer => "Reviewer",
            ManagerRole::SecurityReviewer => "Security reviewer",
            ManagerRole::IntegrationAgent => "Integration",
        }
    }

    /// Whether this role is expected to change files. Two writable roles in one
    /// shared folder is the case that has to be serialised.
    pub fn writes_files(self) -> bool {
        matches!(
            self,
            ManagerRole::FrontendBuilder
                | ManagerRole::BackendBuilder
                | ManagerRole::GeneralBuilder
                | ManagerRole::IntegrationAgent
        )
    }

    fn is_builder(self) -> bool {
        matches!(
            self,
            ManagerRole::FrontendBuilder
                | ManagerRole::BackendBuilder
                | ManagerRole::GeneralBuilder
        )
    }

    /// Lower survives a capacity cut. A build always survives; the roles that
    /// only add confidence are dropped first, and said to be dropped.
    fn keep_priority(self) -> u8 {
        match self {
            // A squad without its Coordinator has nobody to hand the work out,
            // so it outranks even a builder in a capacity cut.
            ManagerRole::Coordinator => 0,
            ManagerRole::FrontendBuilder
            | ManagerRole::BackendBuilder
            | ManagerRole::GeneralBuilder => 0,
            ManagerRole::SecurityReviewer => 1,
            ManagerRole::Reviewer => 2,
            ManagerRole::Tester => 3,
            ManagerRole::IntegrationAgent => 4,
            ManagerRole::Researcher | ManagerRole::Planner | ManagerRole::Scout => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagerTaskStatus {
    /// A dependency has not finished, so nothing has been sent.
    WaitingForDependency,
    Ready,
    Dispatched,
    Running,
    Blocked,
    Failed,
    /// The session ended. Not a claim that the work is done.
    Ended,
    /// Only ever set by a person confirming the acceptance criteria were met.
    Completed,
    Cancelled,
}

/* --- team sizing --- */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedAgent {
    pub role: ManagerRole,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamSizeDecision {
    pub recommended_agent_count: usize,
    pub minimum_useful_agents: usize,
    pub maximum_useful_agents: usize,
    pub available_terminal_count: usize,
    pub reasons: Vec<String>,
    pub rejected_extra_agents: Vec<RejectedAgent>,
    pub confidence: f32,
    pub parallelizable_workstreams: usize,
    pub sequential_workstreams: usize,
}

/* --- tasks --- */

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeRoutingDecision {
    pub selected_runtime_id: String,
    pub selected_runtime_reason: String,
    pub fallback_runtime_id: Option<String>,
    pub confidence: f32,
    pub runtime_capabilities_used: Vec<String>,
}

/// What FlagForge AI recommends, and separately what it can actually put on the
/// command line. `confirmed_model_id` stays empty until a launch really used a
/// model, so nothing in the UI can claim a model that was never sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelDecision {
    pub runtime_id: String,
    pub recommended_model_id: Option<String>,
    pub selected_model_tier: ModelTier,
    pub selected_reasoning_level: Option<ReasoningLevel>,
    pub fallback_model_id: Option<String>,
    pub reasons: Vec<String>,
    pub confidence: f32,
    pub estimated_context_size: usize,
    pub upgrade_conditions: Vec<String>,
    /// Where the recommendation came from: the local model catalog.
    pub source: String,
    /// Filled in at launch, from the flags Rust really built.
    #[serde(default)]
    pub confirmed_model_id: Option<String>,
    #[serde(default)]
    pub confirmed_reasoning_level: Option<ReasoningLevel>,
    #[serde(default)]
    pub launch_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CriterionAssignment {
    pub acceptance_criterion_id: String,
    pub manager_task_id: String,
    pub responsible_agent_role: ManagerRole,
    pub required_evidence_types: Vec<String>,
    /// The task expected to check it, when a separate one exists.
    pub verification_agent_task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerTask {
    pub id: String,
    pub manager_request_id: String,
    pub title: String,
    pub objective: String,
    pub role: ManagerRole,
    pub status: ManagerTaskStatus,
    pub priority: u32,
    pub dependencies: Vec<String>,
    pub can_run_in_parallel: bool,
    pub estimated_complexity: TaskComplexity,
    pub estimated_files: usize,
    pub relevant_files: Vec<String>,
    pub allowed_scope: Vec<String>,
    pub prohibited_scope: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub expected_deliverables: Vec<String>,
    pub proof_requirements: Vec<String>,
    pub assigned_terminal_configuration_id: Option<String>,
    pub routing: RuntimeRoutingDecision,
    pub model: AgentModelDecision,
    pub generated_prompt: String,
    pub prompt_version: u32,
    pub prompt_quality: PromptQualityResult,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerTaskGraph {
    pub manager_request_id: String,
    pub tasks: Vec<ManagerTask>,
    pub criterion_assignments: Vec<CriterionAssignment>,
    /// True when several writable agents would share the project folder.
    pub requires_shared_folder_acknowledgement: bool,
    pub shared_folder_notes: Vec<String>,
}

/// Immutable review snapshot owned by ProofSwarm.
///
/// Manager requests and task graphs remain the execution system's source of
/// truth. This record freezes exactly what the person reviewed so approval can
/// reject a stale browser view without creating any worker-side state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwarmProposalStatus {
    Proposed,
    Approved,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwarmProposalRecord {
    pub id: String,
    pub workspace_configuration_id: String,
    pub manager_request_id: String,
    pub version: u32,
    pub status: SwarmProposalStatus,
    pub request: ManagerRequest,
    pub graph: ManagerTaskGraph,
    pub created_at: u64,
    pub approved_at: Option<u64>,
}

/// Identity/state gate for planning-only approval. Kept pure so stale and
/// duplicate approval behavior is testable without a Tauri window or session.
pub fn swarm_approval_block(
    active_request_id: Option<&str>,
    expected_request_id: &str,
    expected_version: u32,
    request_status: ManagerRequestStatus,
    latest_request_id: &str,
    latest_version: u32,
    latest_status: SwarmProposalStatus,
) -> Option<&'static str> {
    if active_request_id != Some(expected_request_id)
        || latest_request_id != expected_request_id
        || latest_version != expected_version
    {
        return Some("That proposal is stale. Review the current ProofSwarm plan first.");
    }
    if request_status != ManagerRequestStatus::Proposed
        || latest_status != SwarmProposalStatus::Proposed
    {
        return Some("This proposal has already been decided.");
    }
    None
}

/* --- prompt quality --- */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptQualityResult {
    pub is_specific: bool,
    pub has_clear_objective: bool,
    pub has_bounded_scope: bool,
    pub has_acceptance_criteria: bool,
    pub has_verification_instructions: bool,
    pub has_expected_deliverable: bool,
    pub avoids_conflicting_instructions: bool,
    pub avoids_unnecessary_context: bool,
    /// The objective was rewritten rather than copied from the request.
    #[serde(default)]
    pub objective_is_refined: bool,
    #[serde(default)]
    pub objective_adds_useful_specificity: bool,
    #[serde(default)]
    pub context_matches_task_type: bool,
    #[serde(default)]
    pub selected_files_are_relevant: bool,
    #[serde(default)]
    pub build_files_included_only_when_needed: bool,
    #[serde(default)]
    pub ambiguities_resolved: bool,
    #[serde(default)]
    pub destructive_risk_handled: bool,
    #[serde(default)]
    pub criteria_are_task_specific: bool,
    #[serde(default)]
    pub verification_is_task_specific: bool,
    /// The one this milestone exists for: the request is not the objective.
    #[serde(default)]
    pub raw_request_not_used_as_entire_objective: bool,
    pub warnings: Vec<String>,
    /// Out of 100. Below [`MINIMUM_PROMPT_SCORE`] nothing is dispatched.
    pub score: u32,
}

pub const MINIMUM_PROMPT_SCORE: u32 = 70;

impl PromptQualityResult {
    pub fn is_dispatchable(&self) -> bool {
        self.score >= MINIMUM_PROMPT_SCORE
            && self.has_clear_objective
            && self.has_bounded_scope
            && self.has_acceptance_criteria
            && self.has_verification_instructions
            // Hard gates, not points. A prompt that repeats the request, that
            // is still waiting on an answer, or that demolishes without saying
            // what it keeps, is not sendable at any score.
            && self.raw_request_not_used_as_entire_objective
            && self.ambiguities_resolved
            && self.destructive_risk_handled
    }
}

/* --- dispatch --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PromptDispatchStatus {
    WaitingForDependency,
    WaitingForTerminal,
    StartingSession,
    /// The CLI is asking the user something — to trust the folder, to sign in,
    /// or to allow an action. Nothing may be written while it is.
    WaitingForUser,
    /// The session is up and its CLI looks settled.
    ReadyToDispatch,
    Dispatched,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptDispatchRecord {
    pub id: String,
    pub manager_request_id: String,
    pub manager_task_id: String,
    pub terminal_configuration_id: String,
    pub runtime_session_id: Option<String>,
    pub prompt_version: u32,
    pub status: PromptDispatchStatus,
    pub created_at: u64,
    pub dispatched_at: Option<u64>,
    pub failure_summary: Option<String>,
    /// How far the prompt itself got. `status` is about the dispatcher's gates;
    /// this is about the bytes, and the two are not the same thing — a prompt
    /// can be written and still never submitted, which is the bug this
    /// milestone exists to fix.
    #[serde(default)]
    pub submit_status: crate::execute::SubmitStatus,
    #[serde(default)]
    pub allocated_at: Option<u64>,
    #[serde(default)]
    pub launched_at: Option<u64>,
    #[serde(default)]
    pub ready_at: Option<u64>,
    #[serde(default)]
    pub prompt_written_at: Option<u64>,
    #[serde(default)]
    pub submitted_at: Option<u64>,
    #[serde(default)]
    pub failure_code: Option<String>,
    /// True when the terminal was made for this assignment rather than reused.
    #[serde(default)]
    pub terminal_created: bool,
}

/* --- events --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagerEventType {
    ManagerRequestCreated,
    ProjectAnalysisStarted,
    ProjectAnalysisCompleted,
    TeamSizeSelected,
    TaskGraphCreated,
    PromptsGenerated,
    PromptQualityChecked,
    RoutingCompleted,
    UserApproved,
    SessionStartRequested,
    SessionStarted,
    PromptDispatchRequested,
    PromptDispatched,
    DependencyUnblocked,
    AssignmentFailed,
    AssignmentEnded,
    ManagerBlocked,
    ManagerCancelled,
}

/// One operational fact. Deliberately has no field that could hold reasoning,
/// a scratchpad or terminal output — a short human sentence and named values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerEventRecord {
    pub id: String,
    pub manager_request_id: String,
    pub manager_task_id: Option<String>,
    pub event_type: ManagerEventType,
    pub message: String,
    pub created_at: u64,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

/* --- scope signals --- */

const FRONTEND_SIGNALS: &[&str] = &[
    "ui",
    "screen",
    "page",
    "component",
    "css",
    "style",
    "theme",
    "button",
    "layout",
    "modal",
    "dialog",
    "form",
    "menu",
    "navigation",
    "accessibility",
    "react",
    "view",
    "toggle",
    "dark mode",
];

const BACKEND_SIGNALS: &[&str] = &[
    "api",
    "endpoint",
    "server",
    "database",
    "schema",
    "migration",
    "storage",
    "persist",
    "backend",
    "query",
    "cache",
    "queue",
    "webhook",
    "rust",
    "sql",
    "auth",
    "session",
    "token",
];

const SECURITY_AREAS: &[&str] = &["authentication", "payments", "secrets", "security"];

fn mentions(text: &str, signals: &[&str]) -> bool {
    signals.iter().any(|signal| text.contains(signal))
}

/// Which halves of the system a request plausibly touches. Used to decide
/// whether a frontend/backend split is real work or an invented one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scope {
    frontend: bool,
    backend: bool,
    tests: bool,
    security: bool,
    /// The wording is dominated by appearance words. `classify` reads "fix the
    /// padding on the Settings button" as medium on the word "settings" alone,
    /// which is not a reason to put two agents on it.
    cosmetic: bool,
}

fn hits(text: &str, signals: &[&str]) -> usize {
    signals
        .iter()
        .filter(|signal| text.contains(**signal))
        .count()
}

fn detect_scope(request: &str, classification: &TaskClassification) -> Scope {
    let text = request.to_lowercase();
    // One appearance word is enough. "fix" and "settings" are medium signals
    // themselves, so weighing them against "padding" would never call anything
    // cosmetic — and erring towards fewer agents is the whole point.
    Scope {
        cosmetic: hits(&text, LOW_SIGNALS) > 0 && classification.complexity != TaskComplexity::High,
        frontend: mentions(&text, FRONTEND_SIGNALS),
        backend: mentions(&text, BACKEND_SIGNALS),
        // The word "test" appearing is not a testing workstream. "…and update
        // its test" is one existing test moving with the change that broke it,
        // which the builder does while it is already in the file — putting a
        // second agent and a second terminal on that is exactly the filler this
        // Manager is supposed to refuse.
        tests: crate::refine::tests_are_their_own_job(request),
        security: classification
            .sensitive_areas
            .iter()
            .any(|area| SECURITY_AREAS.contains(&area.as_str())),
    }
}

/* --- capacity --- */

/// What the workspace can actually run right now, independent of what the
/// request would like.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceCapacity {
    /// Panes with a ready runtime assigned and no live session.
    pub available_terminals: usize,
    /// Panes FlagForge AI could still create for this plan.
    ///
    /// Approval creates the panes a plan is short of, so sizing the team by
    /// what already exists made a workspace with one terminal permanently a
    /// one-agent workspace — the very thing visible-terminal creation was
    /// added to fix.
    pub creatable_terminals: usize,
    pub total_terminals: usize,
    pub maximum_concurrent: usize,
    pub ready_runtime_ids: Vec<String>,
}

impl WorkspaceCapacity {
    /// How many agents this workspace could really run, counting the panes it
    /// would create.
    pub fn usable_terminals(&self) -> usize {
        (self.available_terminals + self.creatable_terminals).min(self.maximum_concurrent)
    }
}

pub fn capacity_for(
    configuration: &WorkspaceConfiguration,
    runtimes: &[RuntimeDetection],
    busy_terminal_ids: &[String],
) -> WorkspaceCapacity {
    let ready_runtime_ids: Vec<String> = runtimes
        .iter()
        .filter(|runtime| runtime.readiness == RuntimeReadiness::Ready)
        .map(|runtime| runtime.runtime_id.clone())
        .collect();

    let available_terminals = configuration
        .terminals
        .iter()
        .filter(|terminal| {
            terminal
                .runtime_id
                .as_ref()
                .is_some_and(|id| ready_runtime_ids.contains(id))
                && !busy_terminal_ids.contains(&terminal.id)
        })
        .count();

    WorkspaceCapacity {
        available_terminals,
        creatable_terminals: (crate::workspaces::max_terminals() as usize)
            .saturating_sub(configuration.terminals.len()),
        total_terminals: configuration.terminals.len(),
        maximum_concurrent: configuration
            .concurrency
            .maximum_concurrent_sessions
            .min(crate::session::machine_session_capacity()) as usize,
        ready_runtime_ids,
    }
}

/* --- the proposal --- */

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerProposal {
    pub request: ManagerRequest,
    pub classification: TaskClassification,
    /// What FlagForge AI made of the request: the intent it read, the objective
    /// it wrote, what it assumed, and what it still needs to ask.
    pub refinement: crate::refine::PromptRefinementResult,
    pub team: TeamSizeDecision,
    pub graph: ManagerTaskGraph,
    /// Everything the user should read before spending anything.
    pub risks: Vec<String>,
}

/// One role plus what it is for, before ids and prompts exist.
struct Seed {
    role: ManagerRole,
    title: String,
    objective: String,
    allowed_scope: Vec<String>,
    acceptance: Vec<String>,
    deliverables: Vec<String>,
    proof: Vec<String>,
    depends_on_roles: Vec<ManagerRole>,
}

fn frontend_scope(context: &ProjectContext) -> Vec<String> {
    let mut scope: Vec<String> = context
        .relevant_files
        .iter()
        .map(|file| file.relative_path.clone())
        .filter(|path| {
            path.ends_with(".tsx") || path.ends_with(".css") || path.contains("/components/")
        })
        .take(8)
        .collect();
    if scope.is_empty() {
        scope.push("The user interface layer of this project".to_string());
    }
    scope
}

fn backend_scope(context: &ProjectContext) -> Vec<String> {
    let mut scope: Vec<String> = context
        .relevant_files
        .iter()
        .map(|file| file.relative_path.clone())
        .filter(|path| path.ends_with(".rs") || path.ends_with(".sql") || path.contains("/server/"))
        .take(8)
        .collect();
    if scope.is_empty() {
        scope.push("The data, storage and API layer of this project".to_string());
    }
    scope
}

/// Builds the roles this request is genuinely worth, before capacity is applied.
fn useful_roles(
    request: &ManagerRequest,
    classification: &TaskClassification,
    context: &ProjectContext,
    scope: Scope,
    refinement: &crate::refine::PromptRefinementResult,
) -> Vec<Seed> {
    let mut seeds: Vec<Seed> = Vec::new();
    let complexity = classification.complexity;
    let thorough = request.user_budget_preference == BudgetPreference::Thorough;
    let economical = request.user_budget_preference == BudgetPreference::Economical;

    // A researcher only earns a place when the change cannot be located from
    // the request alone. Otherwise the builder reads the code itself.
    let needs_research = complexity == TaskComplexity::High
        && (context.relevance_confidence_low || context.is_large_project);
    if needs_research {
        seeds.push(Seed {
            role: ManagerRole::Researcher,
            title: "Locate the change".to_string(),
            objective: format!(
                "Identify exactly where in {} this change belongs, and report the files and boundaries involved. Change nothing.",
                context.project_name
            ),
            allowed_scope: vec!["Read-only inspection of the whole project".to_string()],
            acceptance: vec![
                "The files that must change are named with a reason for each.".to_string(),
                "Any boundary, migration or contract the change crosses is named.".to_string(),
            ],
            deliverables: vec!["A written map of the change, file by file.".to_string()],
            proof: vec!["Manual inspection of the report against the codebase".to_string()],
            depends_on_roles: vec![],
        });
    }

    // Split the build only when both halves are genuinely in the request and
    // the work is big enough that one agent would be doing two jobs.
    let split_build = scope.frontend
        && scope.backend
        && complexity != TaskComplexity::Low
        && classification.estimated_affected_files >= 4
        && !economical;

    if split_build {
        seeds.push(Seed {
            role: ManagerRole::FrontendBuilder,
            title: "Build the interface".to_string(),
            objective: format!(
                "The user-facing half of this assignment. {}",
                refinement.refined_objective
            ),
            allowed_scope: frontend_scope(context),
            acceptance: vec![
                "The described interface exists and behaves as asked.".to_string(),
                "The project still builds.".to_string(),
            ],
            deliverables: vec!["The interface changes, and the list of files touched.".to_string()],
            proof: vec!["Build result".to_string(), "Manual inspection".to_string()],
            depends_on_roles: if needs_research {
                vec![ManagerRole::Researcher]
            } else {
                vec![]
            },
        });
        seeds.push(Seed {
            role: ManagerRole::BackendBuilder,
            title: "Build the data and storage side".to_string(),
            objective: format!(
                "The data, storage and validation half of this assignment. {}",
                refinement.refined_objective
            ),
            allowed_scope: backend_scope(context),
            acceptance: vec![
                "Data written by the feature survives a restart.".to_string(),
                "Input is validated at the boundary.".to_string(),
                "The project still builds and its existing tests still pass.".to_string(),
            ],
            deliverables: vec!["The data-layer changes, and the list of files touched.".to_string()],
            proof: vec![
                "Build result".to_string(),
                "Test result".to_string(),
                "Restart persistence check".to_string(),
            ],
            depends_on_roles: if needs_research {
                vec![ManagerRole::Researcher]
            } else {
                vec![]
            },
        });
        seeds.push(Seed {
            role: ManagerRole::IntegrationAgent,
            title: "Join the two halves".to_string(),
            objective:
                "Connect the interface to the data layer and make the feature work end to end."
                    .to_string(),
            allowed_scope: vec!["The wiring between the two builders' work".to_string()],
            acceptance: vec![
                "The feature works from the interface through to storage.".to_string(),
                "The project builds and its existing tests still pass.".to_string(),
            ],
            deliverables: vec![
                "The integration changes and a description of what was joined.".to_string(),
            ],
            proof: vec!["Build result".to_string(), "Test result".to_string()],
            depends_on_roles: vec![ManagerRole::FrontendBuilder, ManagerRole::BackendBuilder],
        });
    } else {
        seeds.push(Seed {
            role: ManagerRole::GeneralBuilder,
            title: refinement.assignment_title(),
            // The refined objective, never the raw sentence. This one line is
            // the whole bug this milestone was opened for.
            objective: refinement.refined_objective.clone(),
            allowed_scope: refinement.working_scope(),
            acceptance: refinement.suggested_acceptance_criteria.clone(),
            deliverables: vec![
                "The change, the list of files touched, and why each one changed.".to_string(),
            ],
            proof: refinement.suggested_verification.clone(),
            depends_on_roles: if needs_research {
                vec![ManagerRole::Researcher]
            } else {
                vec![]
            },
        });
    }

    let builder_roles: Vec<ManagerRole> = seeds
        .iter()
        .filter(|seed| seed.role.is_builder())
        .map(|seed| seed.role)
        .collect();
    let after_build = if split_build {
        vec![ManagerRole::IntegrationAgent]
    } else {
        builder_roles.clone()
    };

    // Tests earn an agent when the user asks, when the request is about tests,
    // or when the change is large enough that checking it is a job of its own.
    let wants_tests = request.constraints.require_tests.unwrap_or(
        scope.tests || (complexity == TaskComplexity::High && !economical && !scope.cosmetic),
    );
    if wants_tests {
        seeds.push(Seed {
            role: ManagerRole::Tester,
            title: "Verify the behaviour".to_string(),
            objective: format!(
                "Independently verify that this was actually achieved: {}",
                refinement.refined_objective
            ),
            allowed_scope: vec!["Tests and test fixtures only".to_string()],
            acceptance: vec![
                "Every acceptance criterion is checked and its result reported.".to_string(),
                "A failing check is reported as failing, not worked around.".to_string(),
            ],
            deliverables: vec!["The tests added or run, and their real output.".to_string()],
            proof: vec!["Test result".to_string()],
            depends_on_roles: after_build.clone(),
        });
    }

    // Review earns an agent when the change is broad enough that the builder
    // checking itself is not enough.
    //
    // Two things stop it being handed out by default. The first is the kind of
    // request: changing one existing behaviour is narrow by construction, and
    // `classify` reads almost every real sentence as Medium, so complexity
    // alone put a second agent, a second terminal and a second allowance on
    // "change the greeting so it ends with an exclamation mark". The second is
    // that where a tester already exists, the tester *is* the independent
    // check — a reviewer on top is a third opinion on the same small diff.
    let narrow = refinement.request_type == crate::refine::RequestType::BehaviorChange
        && complexity != TaskComplexity::High;
    let wants_review = request.constraints.require_independent_review.unwrap_or(
        classification.touches_sensitive_area
            || thorough
            || (complexity != TaskComplexity::Low && !scope.cosmetic && !narrow && !wants_tests),
    );
    if wants_review {
        seeds.push(Seed {
            role: ManagerRole::Reviewer,
            title: "Review the change independently".to_string(),
            objective:
                "Read the diff and judge whether the request was met. Do not accept the builder's account of it."
                    .to_string(),
            allowed_scope: vec!["Read-only review of the diff, tests and requirements".to_string()],
            acceptance: vec![
                "Every acceptance criterion is judged met or not met, with evidence.".to_string(),
                "Any risk, regression or missed requirement is named.".to_string(),
            ],
            deliverables: vec!["A verdict per criterion, with what it was based on.".to_string()],
            proof: vec!["Diff review".to_string()],
            depends_on_roles: after_build.clone(),
        });
    }

    if scope.security {
        seeds.push(Seed {
            role: ManagerRole::SecurityReviewer,
            title: "Review the sensitive area".to_string(),
            objective: format!(
                "Review this change for problems in: {}.",
                classification.sensitive_areas.join(", ")
            ),
            allowed_scope: vec!["Read-only security review of the change".to_string()],
            acceptance: vec![
                "Authentication, authorisation, secret handling and input validation are each judged."
                    .to_string(),
                "Anything unsafe is named plainly rather than softened.".to_string(),
            ],
            deliverables: vec!["A security verdict with the specific findings.".to_string()],
            proof: vec!["Security review".to_string()],
            depends_on_roles: after_build,
        });
    }

    seeds
}

/// Two scopes overlap when either could write where the other is working. An
/// entry that names no path at all is treated as project-wide, because it might
/// be — the safe reading, not the convenient one.
pub fn scopes_overlap(left: &[String], right: &[String]) -> bool {
    // Whitespace is what separates a description from a path. Reading "the
    // interface layer of this project." as path-shaped because it ends in a
    // full stop would make two overlapping writers look independent.
    let path_like =
        |entry: &String| !entry.trim().is_empty() && !entry.trim().chars().any(char::is_whitespace);
    if !left.iter().any(path_like) || !right.iter().any(path_like) {
        return true;
    }
    left.iter().filter(|entry| path_like(entry)).any(|a| {
        right
            .iter()
            .filter(|entry| path_like(entry))
            .any(|b| a == b || a.starts_with(&format!("{b}/")) || b.starts_with(&format!("{a}/")))
    })
}

/// Whether one assignment counts as finished for the purpose of releasing the
/// assignments waiting on it.
///
/// A process exiting is not enough, and never was — that is the single rule
/// this function exists to hold. What is enough is the approved policy: the
/// implementation reported *and* its verification finished running (whatever
/// the verification said), or a person deciding to move on anyway.
pub fn dependency_satisfied(
    status: ManagerTaskStatus,
    implementation_reported: bool,
    verification_settled: bool,
    user_override: bool,
) -> bool {
    match status {
        // Only ever set after verification passed.
        ManagerTaskStatus::Completed => true,
        ManagerTaskStatus::Ended => {
            user_override || (implementation_reported && verification_settled)
        }
        _ => false,
    }
}

/// Every task whose dependencies are all satisfied, so its prompt may be sent.
///
/// `satisfied` is decided by the caller from real records rather than from task
/// status alone, because "its process exited" and "its work was checked" are
/// different facts and only the second one may release a dependent.
pub fn ready_task_ids(graph: &ManagerTaskGraph, satisfied: &BTreeSet<String>) -> Vec<String> {
    graph
        .tasks
        .iter()
        .filter(|task| {
            matches!(
                task.status,
                ManagerTaskStatus::Ready | ManagerTaskStatus::WaitingForDependency
            ) && task
                .dependencies
                .iter()
                .all(|dependency| satisfied.contains(dependency))
        })
        .map(|task| task.id.clone())
        .collect()
}

/// A dependent of anything that failed cannot run. Returns the ids to block.
pub fn blocked_by_failure(graph: &ManagerTaskGraph) -> Vec<String> {
    let failed: BTreeSet<&str> = graph
        .tasks
        .iter()
        .filter(|task| task.status == ManagerTaskStatus::Failed)
        .map(|task| task.id.as_str())
        .collect();
    if failed.is_empty() {
        return Vec::new();
    }

    // A dependency of a dependency counts too, so the sweep repeats until it
    // stops finding anything.
    let mut blocked: BTreeSet<String> = BTreeSet::new();
    let mut changed = true;
    while changed {
        changed = false;
        for task in &graph.tasks {
            if task.status == ManagerTaskStatus::Failed || blocked.contains(&task.id) {
                continue;
            }
            let hit = task.dependencies.iter().any(|dependency| {
                failed.contains(dependency.as_str()) || blocked.contains(dependency)
            });
            if hit {
                blocked.insert(task.id.clone());
                changed = true;
            }
        }
    }
    blocked.into_iter().collect()
}

/// The first dependency cycle found, named by task title. A cyclic graph is
/// rejected before approval rather than deadlocking at dispatch.
pub fn find_cycle(tasks: &[ManagerTask]) -> Option<Vec<String>> {
    let index: BTreeMap<&str, &ManagerTask> =
        tasks.iter().map(|task| (task.id.as_str(), task)).collect();

    // Iterative depth-first search with an explicit stack: a cycle is a back
    // edge into a node still on the current path.
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Open,
        Done,
    }
    let mut marks: BTreeMap<&str, Mark> = BTreeMap::new();

    for root in tasks {
        if marks.contains_key(root.id.as_str()) {
            continue;
        }
        let mut path: Vec<&str> = vec![root.id.as_str()];
        let mut cursor: Vec<usize> = vec![0];
        marks.insert(root.id.as_str(), Mark::Open);

        while let Some(&node) = path.last() {
            let position = *cursor.last().expect("a cursor per path entry");
            let task = index.get(node).copied();
            let next = task.and_then(|task| task.dependencies.get(position));

            match next {
                None => {
                    marks.insert(node, Mark::Done);
                    path.pop();
                    cursor.pop();
                }
                Some(dependency) => {
                    *cursor.last_mut().expect("a cursor per path entry") += 1;
                    let dependency = dependency.as_str();
                    match marks.get(dependency) {
                        Some(Mark::Open) => {
                            let start = path
                                .iter()
                                .position(|entry| *entry == dependency)
                                .unwrap_or(0);
                            return Some(
                                path[start..]
                                    .iter()
                                    .map(|id| {
                                        index
                                            .get(id)
                                            .map(|task| task.title.clone())
                                            .unwrap_or_else(|| (*id).to_string())
                                    })
                                    .collect(),
                            );
                        }
                        Some(Mark::Done) => {}
                        None if index.contains_key(dependency) => {
                            marks.insert(dependency, Mark::Open);
                            path.push(dependency);
                            cursor.push(0);
                        }
                        // A dependency on a task that no longer exists is not a
                        // cycle; `validate_graph` reports it separately.
                        None => {}
                    }
                }
            }
        }
    }
    None
}

fn validate_graph_for(graph: &ManagerTaskGraph, require_terminals: bool) -> Vec<String> {
    let mut problems = Vec::new();
    let ids: BTreeSet<&str> = graph.tasks.iter().map(|task| task.id.as_str()).collect();

    if graph.tasks.is_empty() {
        problems.push("This plan has no agents in it.".to_string());
    }

    for task in &graph.tasks {
        for dependency in &task.dependencies {
            if !ids.contains(dependency.as_str()) {
                problems.push(format!(
                    "“{}” waits on a task that is no longer in the plan.",
                    task.title
                ));
            }
        }
        if require_terminals && task.assigned_terminal_configuration_id.is_none() {
            problems.push(format!("“{}” has no terminal to run in.", task.title));
        }
        if !task.prompt_quality.is_dispatchable() {
            problems.push(format!(
                "The prompt for “{}” does not meet the minimum quality bar.",
                task.title
            ));
        }
    }

    if let Some(cycle) = find_cycle(&graph.tasks) {
        problems.push(format!(
            "These tasks depend on each other in a loop: {}.",
            cycle.join(" → ")
        ));
    }

    problems
}

/// Everything that must hold before a ProofSpace graph may execute.
pub fn validate_graph(graph: &ManagerTaskGraph) -> Vec<String> {
    validate_graph_for(graph, true)
}

/// Everything that must hold before a planning-only ProofSwarm graph may be
/// approved. Future terminal ownership is intentionally not required yet.
pub fn validate_swarm_graph(graph: &ManagerTaskGraph) -> Vec<String> {
    validate_graph_for(graph, false)
}

/* --- routing --- */

/// How runtimes are chosen. Held as data rather than written into the routing
/// function, so the preference order can change without touching the logic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingPolicy {
    /// Roles that read broadly before deciding anything.
    pub analysis_first_runtime: String,
    /// Roles that change a contained set of files.
    pub implementation_first_runtime: String,
    /// Review is put on a different runtime from the builder where possible.
    pub prefer_distinct_review_runtime: bool,
}

impl Default for RoutingPolicy {
    fn default() -> Self {
        Self {
            analysis_first_runtime: RUNTIME_CLAUDE_CODE.to_string(),
            implementation_first_runtime: RUNTIME_CODEX_CLI.to_string(),
            prefer_distinct_review_runtime: true,
        }
    }
}

/// Whether a runtime lets FlagForge AI ask for more deliberate thinking. Work
/// that earned the strongest tier is worth putting where that means something.
fn supports_reasoning_control(runtime_id: &str) -> bool {
    model_for_tier(runtime_id, ModelTier::Advanced)
        .is_some_and(|entry| entry.supports_reasoning_level)
}

fn route_runtime(
    role: ManagerRole,
    policy: &RoutingPolicy,
    available: &[String],
    preferred: &[String],
    builder_runtime: Option<&str>,
    wants_reasoning_control: bool,
) -> RuntimeRoutingDecision {
    let pick =
        |wanted: &str| -> Option<String> { available.iter().find(|id| *id == wanted).cloned() };

    // A preference the user set wins, as long as it is actually ready.
    if let Some(chosen) = preferred.iter().find(|id| available.contains(id)) {
        return RuntimeRoutingDecision {
            selected_runtime_id: chosen.clone(),
            selected_runtime_reason: "You asked for this runtime and it is ready.".to_string(),
            fallback_runtime_id: available.iter().find(|id| *id != chosen).cloned(),
            confidence: 0.95,
            runtime_capabilities_used: vec!["user preference".to_string()],
        };
    }

    let reviewing = matches!(
        role,
        ManagerRole::Reviewer | ManagerRole::SecurityReviewer | ManagerRole::Tester
    );

    // Independent review is worth more from a different runtime than the one
    // that wrote the code: a second opinion, not the same opinion again.
    if reviewing && policy.prefer_distinct_review_runtime {
        if let Some(other) = builder_runtime
            .and_then(|builder| available.iter().find(|id| id.as_str() != builder).cloned())
        {
            return RuntimeRoutingDecision {
                selected_runtime_id: other,
                selected_runtime_reason:
                    "A different runtime from the one that wrote the change, so the review is genuinely independent."
                        .to_string(),
                fallback_runtime_id: builder_runtime.map(str::to_string),
                confidence: 0.8,
                runtime_capabilities_used: vec!["independent review".to_string()],
            };
        }
    }

    // The strongest tier is only worth asking for where it can be asked for.
    if wants_reasoning_control && !supports_reasoning_control(&policy.implementation_first_runtime)
    {
        if let Some(capable) = available
            .iter()
            .find(|id| supports_reasoning_control(id))
            .cloned()
        {
            return RuntimeRoutingDecision {
                selected_runtime_id: capable.clone(),
                selected_runtime_reason:
                    "This work earned the strongest tier, and this is the runtime FlagForge AI can actually ask for it on."
                        .to_string(),
                fallback_runtime_id: available.iter().find(|id| **id != capable).cloned(),
                confidence: 0.8,
                runtime_capabilities_used: vec!["model selection".to_string()],
            };
        }
    }

    let (wanted, reason) = match role {
        ManagerRole::Researcher | ManagerRole::Planner => (
            policy.analysis_first_runtime.as_str(),
            "Reads broadly across the project before deciding anything.",
        ),
        ManagerRole::Reviewer | ManagerRole::SecurityReviewer => (
            policy.analysis_first_runtime.as_str(),
            "Judges a change against the whole codebase.",
        ),
        _ => (
            policy.implementation_first_runtime.as_str(),
            "A contained implementation task.",
        ),
    };

    let selected = pick(wanted)
        .or_else(|| available.first().cloned())
        .unwrap_or_default();
    let matched = selected == wanted;

    RuntimeRoutingDecision {
        selected_runtime_id: selected.clone(),
        selected_runtime_reason: if matched {
            reason.to_string()
        } else {
            format!("{reason} The preferred runtime is not ready, so this is the one that is.")
        },
        fallback_runtime_id: available.iter().find(|id| **id != selected).cloned(),
        confidence: if matched { 0.75 } else { 0.5 },
        runtime_capabilities_used: vec![role.label().to_lowercase()],
    }
}

/// The tier a role deserves, before any runtime is chosen. Separating this from
/// [`route_model`] lets the runtime decision know whether the work wants a
/// reasoning control at all.
fn route_tier(
    role: ManagerRole,
    classification: &TaskClassification,
    scope: Scope,
    budget: BudgetPreference,
) -> (ModelTier, Vec<String>) {
    let mut reasons = Vec::new();

    // Sensitive work and broad judgement get the strongest tier; a contained
    // change does not, however much capacity is spare.
    let mut tier = match (role, classification.complexity) {
        (ManagerRole::SecurityReviewer, _) => {
            reasons.push("Security review: the strongest tier available.".to_string());
            ModelTier::Advanced
        }
        (_, TaskComplexity::High) => {
            reasons.push("A high-complexity change.".to_string());
            ModelTier::Advanced
        }
        (ManagerRole::Researcher | ManagerRole::Planner, _) => {
            reasons.push("Reading a whole project rewards a stronger model.".to_string());
            ModelTier::Advanced
        }
        (ManagerRole::Reviewer, _) => {
            reasons.push("Independent review, so not the cheapest tier.".to_string());
            ModelTier::Balanced
        }
        (_, TaskComplexity::Medium) => {
            reasons.push("A contained implementation task.".to_string());
            ModelTier::Balanced
        }
        (_, TaskComplexity::Low) => {
            reasons.push("A small, tightly scoped change.".to_string());
            ModelTier::Economy
        }
    };

    if scope.security && tier != ModelTier::Advanced {
        tier = ModelTier::Advanced;
        reasons.push("The request touches a sensitive area.".to_string());
    }
    if classification.confidence < 0.5 && tier == ModelTier::Economy {
        tier = tier.upgraded();
        reasons.push("The request was hard to classify, so the safer tier.".to_string());
    }
    if budget == BudgetPreference::Economical && tier == ModelTier::Advanced && !scope.security {
        tier = ModelTier::Balanced;
        reasons.push("You asked FlagForge AI to keep usage down.".to_string());
    }

    (tier, reasons)
}

fn route_model(
    runtime_id: &str,
    tier: ModelTier,
    mut reasons: Vec<String>,
    classification: &TaskClassification,
    estimated_context: usize,
) -> AgentModelDecision {
    let reasoning = match tier {
        ModelTier::Economy => ReasoningLevel::Low,
        ModelTier::Balanced => ReasoningLevel::Medium,
        ModelTier::Advanced => ReasoningLevel::High,
    };

    let recommended = model_for_tier(runtime_id, tier);
    let supports_reasoning = recommended
        .as_ref()
        .is_some_and(|entry| entry.supports_reasoning_level);

    if recommended.is_none() {
        reasons.push(
            "This runtime documents no model FlagForge AI can name, so it launches with its own default."
                .to_string(),
        );
    }

    AgentModelDecision {
        runtime_id: runtime_id.to_string(),
        recommended_model_id: recommended
            .as_ref()
            .map(|entry| entry.stable_model_id.clone()),
        selected_model_tier: tier,
        selected_reasoning_level: supports_reasoning.then_some(reasoning),
        fallback_model_id: None,
        reasons,
        confidence: classification.confidence,
        estimated_context_size: estimated_context,
        upgrade_conditions: vec![
            "Raise the tier or the effort level before adding another agent.".to_string(),
        ],
        source: "FlagForge AI local model catalog".to_string(),
        confirmed_model_id: None,
        confirmed_reasoning_level: None,
        launch_notes: Vec::new(),
    }
}

/* --- prompt generation --- */

fn bullets(items: &[String]) -> String {
    if items.is_empty() {
        return "- (none)".to_string();
    }
    items
        .iter()
        .map(|item| format!("- {item}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn role_instructions(role: ManagerRole) -> Vec<String> {
    match role {
        // A squad agent is briefed by its preamble template, not by a generated
        // task prompt, so these two only matter if a Commander plan ever names
        // the role. They still say something true rather than nothing.
        ManagerRole::Coordinator => vec![
            "Break the mission into numbered tasks, each owned by one teammate.".to_string(),
            "Assign every task by messaging the teammate it belongs to.".to_string(),
            "Track what came back and report status; do not build it yourself.".to_string(),
        ],
        ManagerRole::Scout => vec![
            "Research the question and gather what the team needs to decide.".to_string(),
            "Write the findings down where the rest of the squad can read them.".to_string(),
            "Change no files other than your own report.".to_string(),
        ],
        ManagerRole::Researcher | ManagerRole::Planner => vec![
            "Read the files listed above and the code they reach.".to_string(),
            "Write down where the change belongs and why.".to_string(),
            "Change no files.".to_string(),
        ],
        ManagerRole::FrontendBuilder => vec![
            "Read the interface files listed above before editing anything.".to_string(),
            "Implement the change in components, state and styling.".to_string(),
            "Keep keyboard access and visible focus working.".to_string(),
            "Build the project and fix what you broke.".to_string(),
        ],
        ManagerRole::BackendBuilder => vec![
            "Read the data and storage files listed above before editing anything.".to_string(),
            "Implement the change in the data flow, storage and API boundary.".to_string(),
            "Validate input where it enters, not after it is trusted.".to_string(),
            "Build the project and run its existing tests.".to_string(),
        ],
        ManagerRole::GeneralBuilder => vec![
            "Read the files listed above before editing anything.".to_string(),
            "Make the smallest change that meets the objective.".to_string(),
            "Build the project and run its existing tests.".to_string(),
        ],
        ManagerRole::IntegrationAgent => vec![
            "Read what both builders changed.".to_string(),
            "Connect the two halves so the feature works end to end.".to_string(),
            "Build the project and run its existing tests.".to_string(),
        ],
        ManagerRole::Tester => vec![
            "Do not implement the feature. If it is missing, report that it is missing."
                .to_string(),
            "Check each acceptance criterion against what the code actually does.".to_string(),
            "Run the project's own test command and report its real output.".to_string(),
        ],
        ManagerRole::Reviewer => vec![
            "Read the diff yourself. Do not rely on the builder's summary.".to_string(),
            "Judge each acceptance criterion separately, met or not met.".to_string(),
            "Name every risk, regression and missed requirement you find.".to_string(),
        ],
        ManagerRole::SecurityReviewer => vec![
            "Read the diff yourself, with the sensitive area in mind.".to_string(),
            "Check authentication, authorisation, secret handling and input validation."
                .to_string(),
            "State plainly what is unsafe. Do not soften a real finding.".to_string(),
        ],
    }
}

/// The prompt one agent is sent.
///
/// The change that matters here: OBJECTIVE is the *refined* objective, and the
/// user's own sentence appears separately under its own heading. An agent given
/// "make the setting button more rounded" as its whole assignment guesses at
/// everything else; an agent given a refined objective plus the raw request for
/// traceability has both the instruction and the evidence behind it.
#[allow(clippy::too_many_arguments)]
pub fn generate_prompt(
    role: ManagerRole,
    objective: &str,
    project_name: &str,
    working_directory: &str,
    refinement: &crate::refine::PromptRefinementResult,
    allowed_scope: &[String],
    prohibited_scope: &[String],
    acceptance: &[String],
    deliverables: &[String],
    proof: &[String],
    dependency_titles: &[String],
    context_summary: &str,
) -> String {
    let dependencies = if dependency_titles.is_empty() {
        "This assignment has no prerequisites.".to_string()
    } else {
        format!(
            "This assignment runs after: {}. Their work is already in the project folder.",
            dependency_titles.join(", ")
        )
    };

    let files = &refinement.files;
    let inspect = if files.selected_files.is_empty() {
        // Honest: nothing was identified, so nothing is asserted. The search
        // section below is what the agent actually works from.
        "FlagForge AI could not identify the exact file before dispatch. Use SEARCH IF NEEDED below."
            .to_string()
    } else {
        bullets(&files.selected_files)
    };

    let search = if files.search_terms.is_empty() && files.likely_files.is_empty() {
        "Nothing further to search for.".to_string()
    } else {
        let mut lines = Vec::new();
        if files.requires_agent_discovery {
            lines.push(
                "Locate the component this task is about by searching for its visible label, its navigation action, its test identifier, or the reusable component it is built from."
                    .to_string(),
            );
        }
        if !files.likely_files.is_empty() {
            lines.push(format!("Search within: {}", files.likely_files.join(", ")));
        }
        if !files.search_terms.is_empty() {
            lines.push(format!("Search for: {}", files.search_terms.join(", ")));
        }
        lines.join("\n")
    };

    let section = |title: &str, entries: &[String]| -> String {
        if entries.is_empty() {
            String::new()
        } else {
            format!("\n{title}\n{}\n", bullets(entries))
        }
    };

    format!(
        "ROLE\n\
         You are the {role} for this FlagForge AI assignment.\n\n\
         REFINED OBJECTIVE\n\
         {objective}\n\n\
         USER'S ORIGINAL REQUEST\n\
         The person asked for this, in their own words. It is context, not your whole instruction —\n\
         the refined objective above is what you deliver.\n\
         ---\n{raw}\n---\n\n\
         INTERPRETED INTENT\n\
         {intent}\n\
         {confirmed}{assumptions}\n\
         PROJECT CONTEXT\n\
         Project: {project_name}\n\
         Working directory: {working_directory}\n\
         {context_summary}\n\
         {dependencies}\n\n\
         FILES TO INSPECT FIRST\n\
         {inspect}\n\n\
         SEARCH IF NEEDED\n\
         {search}\n\n\
         YOUR SCOPE\n\
         {scope}\n\n\
         PROTECTED AREAS\n\
         {prohibited}\n\n\
         DO NOT CHANGE\n\
         Anything under PROTECTED AREAS above.\n\
         {requirements}\n\
         TASK\n\
         {instructions}\n\n\
         ACCEPTANCE CRITERIA\n\
         {acceptance}\n\n\
         VERIFICATION\n\
         {verification}\n\n\
         DELIVERABLE\n\
         {deliverables}\n\n\
         REPORTING\n\
         Report:\n\
         - files changed\n\
         - commands run\n\
         - checks passed or failed\n\
         - unresolved problems\n\
         - evidence collected\n\
         - assumptions made\n\n\
         Do not claim this assignment succeeded unless you verified it yourself. \
         If you could not verify something, say so.",
        role = role.label(),
        objective = objective.trim(),
        raw = refinement.raw_user_request.trim(),
        intent = refinement.interpreted_intent,
        confirmed = section("CONFIRMED REQUIREMENTS", &refinement.confirmed_requirements),
        assumptions = section("ASSUMPTIONS", &refinement.assumptions),
        requirements = section("IMPLEMENTATION REQUIREMENTS", &refinement.inferred_requirements),
        project_name = project_name,
        working_directory = working_directory,
        context_summary = context_summary,
        dependencies = dependencies,
        inspect = inspect,
        search = search,
        scope = bullets(allowed_scope),
        prohibited = bullets(prohibited_scope),
        instructions = role_instructions(role)
            .iter()
            .enumerate()
            .map(|(index, step)| format!("{}. {step}", index + 1))
            .collect::<Vec<_>>()
            .join("\n"),
        acceptance = bullets(acceptance),
        verification = bullets(proof),
        deliverables = bullets(deliverables),
    )
}

const REQUIRED_SECTIONS: &[(&str, &str)] = &[
    ("ROLE", "the agent's role"),
    ("OBJECTIVE", "a single objective"),
    ("YOUR SCOPE", "what the agent may change"),
    ("DO NOT CHANGE", "what it may not change"),
    ("ACCEPTANCE CRITERIA", "measurable acceptance criteria"),
    ("VERIFICATION", "how to verify the work"),
    ("DELIVERABLE", "what to hand back"),
];

/// Checks a prompt — generated or edited by the user — before it can be sent.
///
/// The generated ones pass by construction; this exists for the edited ones,
/// which is where a missing acceptance criterion actually shows up.
pub fn check_prompt(prompt: &str) -> PromptQualityResult {
    let has = |section: &str| prompt.contains(section);
    let mut warnings = Vec::new();

    for (section, description) in REQUIRED_SECTIONS {
        if !has(section) {
            warnings.push(format!("The prompt does not state {description}."));
        }
    }

    let objective_line = prompt
        .split("OBJECTIVE")
        .nth(1)
        .and_then(|rest| rest.trim_start().lines().next())
        .unwrap_or("")
        .trim()
        .to_string();
    let has_clear_objective = has("OBJECTIVE") && objective_line.len() >= 12;
    if has("OBJECTIVE") && !has_clear_objective {
        warnings.push("The objective is too short to act on.".to_string());
    }

    let is_specific = prompt.len() >= 400;
    if !is_specific {
        warnings.push("The prompt is too thin to be acted on precisely.".to_string());
    }

    // Two instructions that cancel each other out are worse than either alone.
    let lower = prompt.to_lowercase();
    let avoids_conflicting_instructions =
        !(lower.contains("do not change any files") && lower.contains("implement the change"));
    if !avoids_conflicting_instructions {
        warnings.push("The prompt both forbids and requires changing files.".to_string());
    }

    // A prompt that carries the whole project is a prompt nobody reads.
    let avoids_unnecessary_context = prompt.len() <= 8_000;
    if !avoids_unnecessary_context {
        warnings.push("The prompt carries more context than the task needs.".to_string());
    }

    /* --- refinement checks ---
     *
     * Judged from the finished prompt rather than from what produced it, so an
     * edited prompt and a CLI-written one are held to the same bar. Both the
     * refined objective and the raw request are in the text, which is what
     * makes "did you just paste the request in" answerable at all.
     */

    let between = |start: &str, end: &str| -> String {
        prompt
            .split_once(start)
            .and_then(|(_, rest)| rest.split_once(end).map(|(body, _)| body))
            .unwrap_or("")
            .trim()
            .to_string()
    };
    let refined = between("REFINED OBJECTIVE", "USER'S ORIGINAL REQUEST");
    let raw_request = between("USER'S ORIGINAL REQUEST", "INTERPRETED INTENT")
        .lines()
        .filter(|line| !line.trim_start().starts_with("The person asked") && line.trim() != "---")
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();

    let objective_body = if refined.is_empty() {
        objective_line.clone()
    } else {
        refined.clone()
    };
    let raw_request_not_used_as_entire_objective =
        raw_request.is_empty() || !crate::refine::is_raw_repetition(&raw_request, &objective_body);
    if !raw_request_not_used_as_entire_objective {
        warnings.push(
            "The objective is the request repeated back. An agent needs the outcome, not the sentence."
                .to_string(),
        );
    }
    let objective_is_refined = !refined.is_empty();
    let objective_adds_useful_specificity =
        objective_body.split_whitespace().count() >= raw_request.split_whitespace().count() + 6;

    let inspect_section = between("FILES TO INSPECT FIRST", "SEARCH IF NEEDED");
    let inspected: Vec<&str> = inspect_section
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .collect();
    let build_files = inspected
        .iter()
        .filter(|path| crate::refine::looks_like_build_file(path))
        .count();
    let touches_build = lower.contains("build configuration may change")
        || lower.contains("dependency")
        || lower.contains("gradle failure");
    // A visual change whose entire file list is build configuration is the
    // exact failure this milestone exists to fix.
    let build_files_included_only_when_needed =
        touches_build || build_files == 0 || build_files * 2 <= inspected.len();
    if !build_files_included_only_when_needed {
        warnings.push(
            "The files to inspect are mostly build configuration, which this task does not change."
                .to_string(),
        );
    }
    let selected_files_are_relevant = !inspected.is_empty() || has("SEARCH IF NEEDED");
    let context_matches_task_type = has("SEARCH IF NEEDED") || !inspected.is_empty();

    let criteria = between("ACCEPTANCE CRITERIA", "VERIFICATION");
    let criteria_lines: Vec<&str> = criteria
        .lines()
        .filter_map(|line| line.trim().strip_prefix("- "))
        .collect();
    let generic = |line: &str| {
        let lower = line.to_lowercase();
        lower.contains("described in the objective is implemented")
            || lower.contains("still builds and its existing tests still pass")
    };
    let criteria_are_task_specific =
        criteria_lines.iter().any(|line| !generic(line)) && criteria_lines.len() >= 2;
    if !criteria_are_task_specific && !criteria_lines.is_empty() {
        warnings.push(
            "Every acceptance criterion is a generic placeholder. Nothing here is specific to this task."
                .to_string(),
        );
    }

    let verification_body = between("VERIFICATION", "DELIVERABLE").to_lowercase();
    let verification_is_task_specific = verification_body
        .lines()
        .filter(|line| line.trim().starts_with("- "))
        .count()
        >= 2
        || verification_body.split_whitespace().count() > 12;
    if !verification_is_task_specific && has("VERIFICATION") {
        warnings.push(
            "Verification says little more than \"build and test\" where something task-specific is possible."
                .to_string(),
        );
    }

    let ambiguities_resolved = !lower.contains("awaiting confirmation")
        && !lower.contains("awaiting a clearer description");
    if !ambiguities_resolved {
        warnings.push(
            "This assignment is still waiting on an answer and must not be sent.".to_string(),
        );
    }
    // Destructive wording only passes once the prompt itself carries what was
    // confirmed and what is preserved.
    let destructive_words = [
        "delete all",
        "delete everything",
        "erase",
        "wipe",
        "start over",
    ];
    let destructive_risk_handled = !destructive_words
        .iter()
        .any(|word| raw_request.to_lowercase().contains(word))
        || (has("CONFIRMED REQUIREMENTS") && lower.contains("preserv"));
    if !destructive_risk_handled {
        warnings.push(
            "The request is destructive and this prompt does not say what is preserved."
                .to_string(),
        );
    }

    let checks = [
        is_specific,
        has_clear_objective,
        has("YOUR SCOPE") && has("DO NOT CHANGE"),
        has("ACCEPTANCE CRITERIA"),
        has("VERIFICATION"),
        has("DELIVERABLE"),
        avoids_conflicting_instructions,
        avoids_unnecessary_context,
        objective_is_refined,
        objective_adds_useful_specificity,
        context_matches_task_type,
        selected_files_are_relevant,
        build_files_included_only_when_needed,
        ambiguities_resolved,
        destructive_risk_handled,
        criteria_are_task_specific,
        verification_is_task_specific,
        raw_request_not_used_as_entire_objective,
    ];
    let passed = checks.iter().filter(|check| **check).count() as u32;

    PromptQualityResult {
        is_specific,
        has_clear_objective,
        has_bounded_scope: has("YOUR SCOPE") && has("DO NOT CHANGE"),
        has_acceptance_criteria: has("ACCEPTANCE CRITERIA"),
        has_verification_instructions: has("VERIFICATION"),
        has_expected_deliverable: has("DELIVERABLE"),
        avoids_conflicting_instructions,
        avoids_unnecessary_context,
        objective_is_refined,
        objective_adds_useful_specificity,
        context_matches_task_type,
        selected_files_are_relevant,
        build_files_included_only_when_needed,
        ambiguities_resolved,
        destructive_risk_handled,
        criteria_are_task_specific,
        verification_is_task_specific,
        raw_request_not_used_as_entire_objective,
        warnings,
        score: passed * 100 / checks.len() as u32,
    }
}

/// Adds back whatever a weak prompt is missing, and says what was added.
///
/// The repair appends rather than rewrites: the user's own wording is never
/// silently replaced, only completed.
pub fn repair_prompt(prompt: &str, task: &ManagerTask) -> (String, Vec<String>) {
    let mut repaired = prompt.trim_end().to_string();
    let mut notes = Vec::new();

    let mut append = |section: &str, body: String, note: &str| {
        repaired.push_str(&format!("\n\n{section}\n{body}"));
        notes.push(note.to_string());
    };

    if !prompt.contains("ACCEPTANCE CRITERIA") {
        append(
            "ACCEPTANCE CRITERIA",
            bullets(&task.acceptance_criteria),
            "Prompt improved because the original assignment had no measurable acceptance criteria.",
        );
    }
    if !prompt.contains("VERIFICATION") {
        append(
            "VERIFICATION",
            bullets(&task.proof_requirements),
            "Prompt improved because the original assignment did not include measurable verification.",
        );
    }
    if !prompt.contains("DO NOT CHANGE") {
        append(
            "DO NOT CHANGE",
            bullets(&task.prohibited_scope),
            "Prompt improved because the original assignment did not bound what may not change.",
        );
    }
    if !prompt.contains("DELIVERABLE") {
        append(
            "DELIVERABLE",
            bullets(&task.expected_deliverables),
            "Prompt improved because the original assignment did not say what to hand back.",
        );
    }

    (repaired, notes)
}

/* --- corrections --- */

/// A bounded correction sent to the agent that already owns the work.
///
/// Deliberately *not* a new assignment: the same scope, the same prohibitions
/// and every original acceptance criterion are restated, with the new problem
/// and one added regression criterion on top. That is what keeps "the hover
/// animation flickers" from turning into a second team, and what keeps the
/// original bar from being quietly dropped when the agent retries.
///
/// The user's own words are quoted rather than paraphrased, so what the agent
/// is asked to fix is exactly what was reported.
pub fn correction_prompt(task: &ManagerTask, reported_problem: &str, attempt: u32) -> String {
    let problem = reported_problem.trim();
    format!(
        "ROLE\n\
         You are still the {role} on this assignment. This is a correction to the work you already have, not a new task.\n\n\
         OBJECTIVE\n\
         {objective}\n\n\
         CURRENT SITUATION\n\
         The change did not hold. This is what was reported, verbatim:\n\
         ---\n{problem}\n---\n\
         This is correction {attempt} for this assignment.\n\n\
         YOUR SCOPE\n\
         {scope}\n\n\
         DO NOT CHANGE\n\
         {prohibited}\n\n\
         TASK\n\
         1. Reproduce the reported problem before changing anything. If you cannot reproduce it, say so and stop.\n\
         2. Find the cause rather than suppressing the symptom.\n\
         3. Make the smallest change that fixes it inside the scope above.\n\
         4. Re-check every original acceptance criterion, not only the new one.\n\n\
         ACCEPTANCE CRITERIA\n\
         {acceptance}\n\
         - The reported problem no longer occurs, and you have observed that yourself.\n\
         - Nothing that already worked has regressed.\n\n\
         VERIFICATION\n\
         {verification}\n\
         - State how you confirmed the reported problem is gone.\n\n\
         DELIVERABLE\n\
         {deliverables}\n\n\
         REPORTING\n\
         Report:\n\
         - files changed\n\
         - commands run\n\
         - checks passed or failed\n\
         - unresolved problems\n\
         - evidence collected\n\
         - assumptions made\n\n\
         Do not claim this is fixed unless you verified it yourself. If the cause is outside your scope, \
         stop and report it rather than widening the change.",
        role = task.role.label(),
        objective = task.objective.trim(),
        problem = problem,
        attempt = attempt,
        scope = bullets(&task.allowed_scope),
        prohibited = bullets(&task.prohibited_scope),
        acceptance = bullets(&task.acceptance_criteria),
        verification = bullets(&task.proof_requirements),
        deliverables = bullets(&task.expected_deliverables),
    )
}

/// Which assignment a reported problem belongs to.
///
/// The one whose scope the report names, else the one that was most recently
/// sent. Never a new agent: a correction goes back to whoever did the work.
pub fn responsible_task<'a>(
    graph: &'a ManagerTaskGraph,
    report: &str,
    most_recent_task_id: Option<&str>,
) -> Option<&'a ManagerTask> {
    let lower = report.to_lowercase();

    // A report that names a file lands on whoever owns that file.
    let named = graph.tasks.iter().find(|task| {
        task.allowed_scope
            .iter()
            .chain(task.relevant_files.iter())
            .any(|entry| {
                let entry = entry.to_lowercase();
                entry.len() > 4 && lower.contains(&entry)
            })
    });
    if named.is_some() {
        return named;
    }

    most_recent_task_id
        .and_then(|id| graph.tasks.iter().find(|task| task.id == id))
        .or_else(|| {
            // Otherwise the builder that changed things, not a reviewer.
            graph
                .tasks
                .iter()
                .find(|task| task.role.is_builder())
                .or_else(|| graph.tasks.first())
        })
}

/* --- the proposal --- */

fn context_summary(context: &ProjectContext) -> String {
    let mut parts = Vec::new();
    if !context.languages.is_empty() {
        parts.push(format!("Languages: {}.", context.languages.join(", ")));
    }
    if !context.frameworks.is_empty() {
        parts.push(format!("Frameworks: {}.", context.frameworks.join(", ")));
    }
    if !context.likely_build_commands.is_empty() {
        parts.push(format!(
            "Build: {}.",
            context.likely_build_commands.join(", ")
        ));
    }
    if !context.likely_test_commands.is_empty() {
        parts.push(format!(
            "Tests: {}.",
            context.likely_test_commands.join(", ")
        ));
    }
    if let Some(branch) = context.git.current_branch.as_deref() {
        parts.push(format!("Git branch: {branch}."));
    }
    parts.join(" ")
}

fn prohibited_for(
    request: &ManagerRequest,
    role: ManagerRole,
    refinement: &crate::refine::PromptRefinementResult,
) -> Vec<String> {
    let mut prohibited = request.constraints.protected_paths.clone();
    // Whatever the destructive assessment recommended keeping is a prohibition,
    // not advice. Nothing may delete these without the user having said so.
    for candidate in &refinement.destructive_risk.preservation_candidates {
        prohibited.push(candidate.clone());
    }
    if refinement.destructive_risk.destructive_language_detected {
        prohibited.push(
            "Never run a reset, clean, force-delete or mass deletion, and never remove anything outside this project folder."
                .to_string(),
        );
    }
    for excluded in refinement.files.excluded_files.iter().take(6) {
        prohibited.push(format!("{excluded} — not part of this task"));
    }
    if !role.writes_files() {
        prohibited.push("Any file. This assignment is read-only.".to_string());
    }
    prohibited.push("Anything outside the scope listed above.".to_string());
    prohibited.push(
        "Git history: do not commit, push, rebase or reset unless explicitly asked.".to_string(),
    );
    prohibited
}

/// Turns one request into a full proposal: how many agents, which ones, in what
/// order, on which runtime and model, with the prompt each will be sent.
///
/// Nothing is started here. The result is what the user reads before deciding.
#[allow(clippy::too_many_arguments)]
pub fn propose(
    request: &ManagerRequest,
    classification: &TaskClassification,
    refinement: &crate::refine::PromptRefinementResult,
    context: &ProjectContext,
    configuration: &WorkspaceConfiguration,
    capacity: &WorkspaceCapacity,
    policy: &RoutingPolicy,
    estimated_context: usize,
) -> ManagerProposal {
    let scope = detect_scope(&request.user_request, classification);
    let mut seeds = useful_roles(request, classification, context, scope, refinement);
    let minimum_useful = 1_usize;
    let maximum_useful = seeds.len();

    let mut reasons = vec![match classification.complexity {
        TaskComplexity::Low => "This reads as a small, contained change.".to_string(),
        TaskComplexity::Medium => "This reads as a contained feature.".to_string(),
        TaskComplexity::High => "This reads as a broad change across the project.".to_string(),
    }];
    reasons.push(format!(
        "Around {} file{} look likely to change.",
        classification.estimated_affected_files,
        if classification.estimated_affected_files == 1 {
            ""
        } else {
            "s"
        }
    ));
    if scope.frontend && scope.backend {
        reasons.push("The request names both interface and data work.".to_string());
    }
    if scope.security {
        reasons.push(format!(
            "It touches {}, so it gets an independent security review.",
            classification.sensitive_areas.join(" and ")
        ));
    }

    // Capacity is a ceiling. The team is cut down to it, never padded up to it.
    let ceiling = [
        // Counting the panes approval would create, not only the ones that
        // already exist.
        capacity.usable_terminals(),
        capacity.maximum_concurrent,
        request.maximum_agents.unwrap_or(usize::MAX),
    ]
    .into_iter()
    .min()
    .unwrap_or(1)
    .max(1);

    let mut rejected: Vec<RejectedAgent> = Vec::new();

    // Two builders that no longer fit become one builder, rather than one half
    // of the work having nobody.
    if seeds.len() > ceiling && seeds.iter().filter(|seed| seed.role.is_builder()).count() > 1 {
        let general = useful_roles(
            &ManagerRequest {
                user_budget_preference: BudgetPreference::Economical,
                ..request.clone()
            },
            classification,
            context,
            scope,
            refinement,
        );
        rejected.push(RejectedAgent {
            role: ManagerRole::FrontendBuilder,
            reason: "There is not room for a split build, so one builder does both halves."
                .to_string(),
        });
        seeds = general;
    }

    while seeds.len() > ceiling {
        // Drop the least load-bearing role that is still present.
        let Some(position) = seeds
            .iter()
            .enumerate()
            .max_by_key(|(index, seed)| (seed.role.keep_priority(), *index))
            .map(|(index, _)| index)
        else {
            break;
        };
        let dropped = seeds.remove(position);
        rejected.push(RejectedAgent {
            role: dropped.role,
            reason: if ceiling == capacity.usable_terminals() {
                format!(
                    "This workspace can run {} agent{} at once, so this one was not selected.",
                    capacity.usable_terminals(),
                    if capacity.usable_terminals() == 1 {
                        ""
                    } else {
                        "s"
                    }
                )
            } else {
                "Beyond the agent limit set for this request.".to_string()
            },
        });
    }

    // Anything that was useful but not needed is recorded too, so the count can
    // be argued with rather than taken on trust.
    for role in [
        ManagerRole::Researcher,
        ManagerRole::Tester,
        ManagerRole::Reviewer,
        ManagerRole::IntegrationAgent,
    ] {
        if !seeds.iter().any(|seed| seed.role == role)
            && !rejected.iter().any(|entry| entry.role == role)
        {
            rejected.push(RejectedAgent {
                role,
                reason: match role {
                    ManagerRole::Researcher => {
                        "The change can be located from the request, so no separate research pass."
                            .to_string()
                    }
                    ManagerRole::Tester => {
                        "The builder can verify a change this size itself.".to_string()
                    }
                    ManagerRole::Reviewer => "Too small to be worth a second opinion.".to_string(),
                    _ => "Nothing to integrate: one builder owns the whole change.".to_string(),
                },
            });
        }
    }

    // Terminals: whichever panes are assigned a ready runtime, in order.
    let assignable: Vec<&crate::workspaces::TerminalConfiguration> = configuration
        .terminals
        .iter()
        .filter(|terminal| {
            terminal
                .runtime_id
                .as_ref()
                .is_some_and(|id| capacity.ready_runtime_ids.contains(id))
        })
        .collect();

    let mut tasks: Vec<ManagerTask> = Vec::new();
    let mut criterion_assignments: Vec<CriterionAssignment> = Vec::new();
    let by_role: BTreeMap<ManagerRole, String> = seeds
        .iter()
        .enumerate()
        .map(|(index, seed)| (seed.role, format!("{}_t{index}", request.id)))
        .collect();

    // Filled in by the first builder, so review can be routed somewhere else.
    // Builders come first in `seeds`, so it is known by the time review needs it.
    let mut builder_runtime: Option<String> = None;

    for (index, seed) in seeds.iter().enumerate() {
        let id = by_role[&seed.role].clone();
        let dependencies: Vec<String> = seed
            .depends_on_roles
            .iter()
            .filter_map(|role| by_role.get(role).cloned())
            .collect();

        let (tier, tier_reasons) = route_tier(
            seed.role,
            classification,
            scope,
            request.user_budget_preference,
        );

        let routing = route_runtime(
            seed.role,
            policy,
            &capacity.ready_runtime_ids,
            &request.constraints.preferred_runtime_ids,
            builder_runtime.as_deref(),
            tier == ModelTier::Advanced,
        );
        if seed.role.writes_files() && builder_runtime.is_none() {
            builder_runtime = Some(routing.selected_runtime_id.clone());
        }

        // A pane whose runtime matches the routing decision, else any pane.
        let terminal = assignable
            .iter()
            .find(|terminal| {
                terminal.runtime_id.as_deref() == Some(routing.selected_runtime_id.as_str())
                    && !tasks.iter().any(|task| {
                        task.assigned_terminal_configuration_id.as_deref() == Some(&terminal.id)
                    })
            })
            .or_else(|| {
                assignable.iter().find(|terminal| {
                    !tasks.iter().any(|task| {
                        task.assigned_terminal_configuration_id.as_deref() == Some(&terminal.id)
                    })
                })
            })
            .map(|terminal| terminal.id.clone());

        let model = route_model(
            &routing.selected_runtime_id,
            tier,
            tier_reasons,
            classification,
            estimated_context,
        );

        let prohibited = prohibited_for(request, seed.role, refinement);
        let dependency_titles: Vec<String> = dependencies
            .iter()
            .filter_map(|dependency| {
                seeds
                    .iter()
                    .enumerate()
                    .find(|(other, _)| by_role[&seeds[*other].role] == *dependency)
                    .map(|(_, other)| other.title.clone())
            })
            .collect();

        let mut prompt = generate_prompt(
            seed.role,
            &seed.objective,
            &context.project_name,
            &context.project_path,
            refinement,
            &seed.allowed_scope,
            &prohibited,
            &seed.acceptance,
            &seed.deliverables,
            &seed.proof,
            &dependency_titles,
            &context_summary(context),
        );
        if configuration.product_mode == crate::workspaces::ProductMode::ProofSwarm {
            prompt.push_str(
                "\n\nPROOFSWARM REPORTING CONTRACT\n\
                 Send coordination updates only as JSON between these exact delimiters:\n\
                 <<<PROOFSWARM_MESSAGE>>> and <<<END_PROOFSWARM_MESSAGE>>>.\n\
                 Fields: recipientAgentIds, messageType, subject, content, relatedTaskIds, relatedCriterionIds, priority, hopCount.\n\
                 Finish with one JSON completion claim between:\n\
                 <<<PROOFSWARM_REPORT>>> and <<<END_PROOFSWARM_REPORT>>>.\n\
                 Fields: summary, filesChanged, commandsRun, checks, unresolvedProblems, claimedEvidence, handoffNotes, runInstructionsSuggested, status.\n\
                 This report is a claim; ProofSwarm verifies it independently.",
            );
        }
        let quality = check_prompt(&prompt);

        for (criterion, text) in seed.acceptance.iter().enumerate() {
            let verifier = by_role
                .get(&ManagerRole::Reviewer)
                .or_else(|| by_role.get(&ManagerRole::Tester))
                .filter(|verifier| **verifier != id)
                .cloned();
            criterion_assignments.push(CriterionAssignment {
                acceptance_criterion_id: format!("{id}_c{criterion}"),
                manager_task_id: id.clone(),
                responsible_agent_role: seed.role,
                required_evidence_types: seed.proof.clone(),
                verification_agent_task_id: verifier,
            });
            let _ = text;
        }

        tasks.push(ManagerTask {
            id,
            manager_request_id: request.id.clone(),
            title: seed.title.clone(),
            objective: seed.objective.clone(),
            role: seed.role,
            status: if dependencies.is_empty() {
                ManagerTaskStatus::Ready
            } else {
                ManagerTaskStatus::WaitingForDependency
            },
            priority: index as u32,
            dependencies,
            can_run_in_parallel: true,
            estimated_complexity: classification.complexity,
            estimated_files: classification.estimated_affected_files,
            relevant_files: refinement.files.selected_files.clone(),
            allowed_scope: seed.allowed_scope.clone(),
            prohibited_scope: prohibited,
            acceptance_criteria: seed.acceptance.clone(),
            expected_deliverables: seed.deliverables.clone(),
            proof_requirements: seed.proof.clone(),
            assigned_terminal_configuration_id: terminal,
            routing,
            model,
            generated_prompt: prompt,
            prompt_version: 1,
            prompt_quality: quality,
        });
    }

    let (requires_acknowledgement, shared_folder_notes) = apply_shared_folder_safety(&mut tasks);

    let parallel = tasks
        .iter()
        .filter(|task| task.dependencies.is_empty() && task.can_run_in_parallel)
        .count();
    let sequential = tasks.len().saturating_sub(parallel);

    reasons.push(if configuration.product_mode == crate::workspaces::ProductMode::ProofSwarm {
        format!(
            "{} agent{} selected from the request's workstreams; no worker starts from this proposal.",
            tasks.len(),
            if tasks.len() == 1 { "" } else { "s" },
        )
    } else {
        format!(
            "{} agent{} selected; {} of {} terminals stay idle.",
            tasks.len(),
            if tasks.len() == 1 { "" } else { "s" },
            capacity.total_terminals.saturating_sub(tasks.len()),
            capacity.total_terminals,
        )
    });

    let mut risks = Vec::new();
    if requires_acknowledgement {
        risks.push(
            "Several agents that write files will share one project folder. FlagForge AI cannot isolate them and does not merge their changes."
                .to_string(),
        );
    }
    if classification.confidence < 0.5 {
        risks.push(
            "The request was hard to classify, so this plan is a starting point rather than a confident one."
                .to_string(),
        );
    }
    if context.relevance_confidence_low {
        risks.push(
            "FlagForge AI is not confident it found the right files, so check the scope on each agent."
                .to_string(),
        );
    }
    risks.push(
        "Each session uses your own Claude or ChatGPT account limits. Running several at once uses them faster."
            .to_string(),
    );

    let team = TeamSizeDecision {
        recommended_agent_count: tasks.len(),
        minimum_useful_agents: minimum_useful,
        maximum_useful_agents: maximum_useful,
        available_terminal_count: capacity.available_terminals,
        reasons,
        rejected_extra_agents: rejected,
        confidence: classification.confidence,
        parallelizable_workstreams: parallel,
        sequential_workstreams: sequential,
    };

    ManagerProposal {
        request: ManagerRequest {
            status: ManagerRequestStatus::Proposed,
            updated_at: now_millis(),
            ..request.clone()
        },
        classification: classification.clone(),
        refinement: refinement.clone(),
        team,
        graph: ManagerTaskGraph {
            manager_request_id: request.id.clone(),
            tasks,
            criterion_assignments,
            requires_shared_folder_acknowledgement: requires_acknowledgement,
            shared_folder_notes,
        },
        risks,
    }
}

/// Serialises writable tasks whose scopes overlap.
///
/// Every agent works in the same folder, so two builders editing the same area
/// at once would fight. Rather than claiming they will not, the second one is
/// made to wait for the first.
fn apply_shared_folder_safety(tasks: &mut [ManagerTask]) -> (bool, Vec<String>) {
    let mut notes = Vec::new();
    let writable: Vec<(usize, String, Vec<String>)> = tasks
        .iter()
        .enumerate()
        .filter(|(_, task)| task.role.writes_files())
        .map(|(index, task)| (index, task.id.clone(), task.allowed_scope.clone()))
        .collect();

    for position in 0..writable.len() {
        for earlier in 0..position {
            let (index, _, scope) = &writable[position];
            let (_, earlier_id, earlier_scope) = &writable[earlier];
            if !scopes_overlap(scope, earlier_scope) {
                continue;
            }
            let task = &mut tasks[*index];
            if task.dependencies.contains(earlier_id) {
                continue;
            }
            task.dependencies.push(earlier_id.clone());
            task.can_run_in_parallel = false;
            task.status = ManagerTaskStatus::WaitingForDependency;
            notes.push(format!(
                "“{}” runs after the earlier build rather than beside it: their file scopes overlap and the folder is shared.",
                task.title
            ));
        }
    }

    // More than one writable agent live at once is the case a person must
    // accept, whether or not the scopes look separate.
    let parallel_writers = tasks
        .iter()
        .filter(|task| task.role.writes_files() && task.can_run_in_parallel)
        .count();
    if parallel_writers > 1 {
        notes.push(
            "Shared-folder mode is not isolated. FlagForge AI will not claim these agents cannot conflict."
                .to_string(),
        );
    }

    (parallel_writers > 1, notes)
}

/* --- the commander's plan message --- */

/// The plan, stated plainly enough to be argued with before it costs anything.
///
/// Everything a person needs in order to say no is here in one message: how
/// many agents, which runtime and model each gets, what each is actually being
/// told to do, what runs at the same time and what waits, which terminals will
/// be reused, which will be created, which are left alone, what it will spend,
/// and how the result will be checked. Vague wording here is how a plan gets
/// approved that nobody really read.
pub fn commander_plan(
    proposal: &ManagerProposal,
    allocation: Option<&crate::execute::AllocationPlan>,
    runtime_name: &dyn Fn(&str) -> String,
) -> String {
    commander_plan_for(proposal, allocation, runtime_name, false)
}

/// ProofSwarm review copy. It describes future assignments and dependencies,
/// never terminal creation or work starting from approval.
pub fn swarm_plan(proposal: &ManagerProposal, runtime_name: &dyn Fn(&str) -> String) -> String {
    commander_plan_for(proposal, None, runtime_name, true)
}

fn commander_plan_for(
    proposal: &ManagerProposal,
    allocation: Option<&crate::execute::AllocationPlan>,
    runtime_name: &dyn Fn(&str) -> String,
    planning_only: bool,
) -> String {
    let tasks = &proposal.graph.tasks;
    let count = tasks.len();

    let mut runtimes: Vec<(String, usize)> = Vec::new();
    for task in tasks {
        let name = runtime_name(&task.routing.selected_runtime_id);
        match runtimes.iter_mut().find(|(existing, _)| existing == &name) {
            Some((_, total)) => *total += 1,
            None => runtimes.push((name, 1)),
        }
    }

    let mut lines = vec!["Plan ready".to_string(), String::new()];
    lines.push(if planning_only {
        "Proposed isolated roster:".to_string()
    } else {
        "Starting after approval:".to_string()
    });
    for (name, total) in &runtimes {
        lines.push(if planning_only {
            format!(
                "- {total} {name} assignment{}",
                if *total == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "- {total} {name} terminal agent{}",
                if *total == 1 { "" } else { "s" }
            )
        });
    }
    lines.push(String::new());

    for (index, task) in tasks.iter().enumerate() {
        lines.push(format!("Agent {} — {}", index + 1, task.role.label()));
        lines.push("Task:".to_string());
        lines.push(task.objective.trim().to_string());

        let decision = allocation.and_then(|plan| {
            plan.decisions
                .iter()
                .find(|entry| entry.assignment_id == task.id)
        });
        if !planning_only {
            lines.push("Terminal:".to_string());
            lines.push(match decision.map(|entry| entry.allocation_type) {
                Some(crate::execute::AllocationType::CreatedNew) => format!(
                    "New visible terminal — “{}”",
                    decision
                        .map(|entry| entry.display_name.clone())
                        .unwrap_or_default()
                ),
                Some(crate::execute::AllocationType::ReusedExisting) => decision
                    .and_then(|entry| entry.reuse_reason.clone())
                    .unwrap_or_else(|| "An existing idle terminal".to_string()),
                Some(_) => decision
                    .and_then(|entry| entry.warnings.first().cloned())
                    .unwrap_or_else(|| "Not allocated yet.".to_string()),
                None => "A visible terminal in this workspace".to_string(),
            });
        }

        lines.push("Runtime:".to_string());
        lines.push(runtime_name(&task.routing.selected_runtime_id));

        lines.push("Model:".to_string());
        lines.push(match task.model.recommended_model_id.as_deref() {
            // Honest: what FlagForge AI will ask for, not what will answer.
            Some(model) => format!(
                "{model} · recommended{}",
                task.model
                    .selected_reasoning_level
                    .map(|level| format!(", {level:?} effort").to_lowercase())
                    .unwrap_or_default()
            ),
            None => format!(
                "{:?} tier · this CLI's own default, which it does not report back",
                task.model.selected_model_tier
            ),
        });

        lines.push("Runs:".to_string());
        lines.push(if task.dependencies.is_empty() {
            if planning_only {
                "Ready first after isolated workspace preparation and launch.".to_string()
            } else {
                "As soon as you approve, alongside the others that have nothing to wait for."
                    .to_string()
            }
        } else {
            let waiting: Vec<String> = task
                .dependencies
                .iter()
                .filter_map(|id| {
                    tasks
                        .iter()
                        .find(|other| &other.id == id)
                        .map(|other| other.title.clone())
                })
                .collect();
            format!("After {}.", waiting.join(", "))
        });

        lines.push("Verification:".to_string());
        lines.push(if task.proof_requirements.is_empty() {
            "Diff review.".to_string()
        } else {
            task.proof_requirements.join(", ")
        });
        lines.push(String::new());
    }

    let parallel = tasks
        .iter()
        .filter(|task| task.dependencies.is_empty())
        .count();
    lines.push(if planning_only {
        format!(
            "{parallel} of {count} can run in parallel after launch; {} wait on verified prerequisites.",
            count - parallel
        )
    } else {
        format!(
            "{parallel} of {count} start immediately; {} wait on a prerequisite.",
            count - parallel
        )
    });

    if let Some(plan) = allocation {
        lines.push(format!(
            "Terminals: {} reused, {} created, {} left untouched.",
            plan.reused, plan.created, plan.left_alone
        ));
        if let Some(problem) = plan.capacity_problem.as_deref() {
            lines.push(problem.to_string());
        }
    }

    lines.push(if planning_only {
        "Approval saves this exact proposal only. Workspace preparation and visible launch remain separate explicit steps."
            .to_string()
    } else {
        "Usage: every session spends your own signed-in Claude or ChatGPT allowance, and running several at once spends it faster."
            .to_string()
    });

    lines.join("\n")
}

#[cfg(test)]
mod tests;

/* --- dispatch --- */

/// Why a prompt may not be sent yet, or `None` when it may.
///
/// Every gate the milestone requires is checked here rather than in the
/// command, so the rule is one function and the test can call it directly.
/// Ownership is checked by identity, not by trusting what the renderer named.
pub struct DispatchContext<'a> {
    pub request: &'a ManagerRequest,
    pub graph: &'a ManagerTaskGraph,
    pub task_id: &'a str,
    /// The live session found for the task's own terminal, if any.
    pub session_workspace_id: Option<&'a str>,
    pub session_terminal_id: Option<&'a str>,
    pub session_is_running: bool,
    /// The CLI has produced output and then gone quiet.
    pub cli_settled: bool,
    /// The CLI is on a question only the user may answer: a trust dialog, a
    /// sign-in, or a permission prompt.
    ///
    /// This is the most important gate in the file. A settled CLI and a CLI
    /// waiting for a keypress look identical from the outside — both have
    /// printed and gone quiet — and pasting an assignment into the second one
    /// ends with FlagForge AI's own carriage return selecting whatever option was
    /// highlighted. That is auto-approving a permission prompt, which FlagForge AI
    /// must never do, so it is refused here rather than hoped against.
    pub cli_awaiting_user: bool,
    /// The user pressed "Send assignment now" rather than waiting.
    pub user_confirmed_ready: bool,
    pub already_dispatched_versions: &'a [u32],
    /// A clarification the Manager asked for and has not been given. Nothing
    /// this request produced may be sent while one is open — that is the whole
    /// safety property for destructive wording.
    pub blocking_questions_open: bool,
    /// Assignments whose work is genuinely finished, by [`dependency_satisfied`]
    /// rather than by their process having exited.
    pub satisfied_dependencies: &'a BTreeSet<String>,
}

pub fn dispatch_block(context: &DispatchContext<'_>) -> Option<String> {
    let Some(task) = context
        .graph
        .tasks
        .iter()
        .find(|task| task.id == context.task_id)
    else {
        return Some("That assignment is not part of this plan.".to_string());
    };

    if !matches!(
        context.request.status,
        ManagerRequestStatus::Approved
            | ManagerRequestStatus::Dispatching
            | ManagerRequestStatus::Running
    ) {
        return Some("This plan has not been approved yet.".to_string());
    }

    if context.blocking_questions_open {
        return Some(
            "The Manager is still waiting on your answer, so nothing has been sent.".to_string(),
        );
    }
    if !task.prompt_quality.is_dispatchable() {
        return Some("That assignment's prompt does not meet the minimum quality bar.".to_string());
    }

    let failed: BTreeSet<&str> = context
        .graph
        .tasks
        .iter()
        .filter(|other| other.status == ManagerTaskStatus::Failed)
        .map(|other| other.id.as_str())
        .collect();

    if task
        .dependencies
        .iter()
        .any(|dependency| failed.contains(dependency.as_str()))
    {
        return Some("Something this assignment depends on failed.".to_string());
    }
    if !task
        .dependencies
        .iter()
        .all(|dependency| context.satisfied_dependencies.contains(dependency))
    {
        return Some("This assignment is still waiting on another one.".to_string());
    }

    // The prompt goes to this task's own pane, in this task's own workspace, or
    // it does not go at all.
    let Some(terminal) = task.assigned_terminal_configuration_id.as_deref() else {
        return Some("That assignment has no terminal.".to_string());
    };
    if context.session_terminal_id != Some(terminal) {
        return Some("No session is running in that assignment's terminal.".to_string());
    }
    if context.session_workspace_id != Some(context.request.workspace_configuration_id.as_str()) {
        return Some("That session belongs to a different workspace.".to_string());
    }
    if !context.session_is_running {
        return Some("That session is not running.".to_string());
    }

    // Before anything about duplicates or readiness: never type into a question.
    if context.cli_awaiting_user {
        return Some(
            "That agent is waiting for you to answer something in its own terminal. Open it and answer there — FlagForge AI never answers a CLI's prompt for you."
                .to_string(),
        );
    }

    // Once per prompt version: a re-render must not send the same text twice.
    if context
        .already_dispatched_versions
        .contains(&task.prompt_version)
    {
        return Some("This assignment has already been sent.".to_string());
    }

    if !context.cli_settled && !context.user_confirmed_ready {
        return Some(
            "Waiting for the CLI to finish starting. Use “Send assignment now” to send it anyway."
                .to_string(),
        );
    }

    None
}

/// The status a dispatch row should show, from what is really true right now.
pub fn dispatch_status(context: &DispatchContext<'_>) -> PromptDispatchStatus {
    let Some(task) = context
        .graph
        .tasks
        .iter()
        .find(|task| task.id == context.task_id)
    else {
        return PromptDispatchStatus::Failed;
    };

    if context
        .already_dispatched_versions
        .contains(&task.prompt_version)
    {
        return PromptDispatchStatus::Dispatched;
    }
    if !task
        .dependencies
        .iter()
        .all(|dependency| context.satisfied_dependencies.contains(dependency))
    {
        return PromptDispatchStatus::WaitingForDependency;
    }
    if context.session_terminal_id.is_none() {
        return PromptDispatchStatus::WaitingForTerminal;
    }
    if !context.session_is_running {
        return PromptDispatchStatus::StartingSession;
    }
    // Said as its own state rather than folded into "starting", because the
    // difference matters to the user: one resolves itself and one will not
    // until they open that terminal.
    if context.cli_awaiting_user {
        return PromptDispatchStatus::WaitingForUser;
    }
    if !context.cli_settled {
        return PromptDispatchStatus::StartingSession;
    }
    PromptDispatchStatus::ReadyToDispatch
}

pub fn event(
    request_id: &str,
    task_id: Option<&str>,
    event_type: ManagerEventType,
    message: impl Into<String>,
    index: usize,
) -> ManagerEventRecord {
    ManagerEventRecord {
        id: format!("mev_{}_{index}", now_millis()),
        manager_request_id: request_id.to_string(),
        manager_task_id: task_id.map(str::to_string),
        event_type,
        message: message.into(),
        created_at: now_millis(),
        metadata: BTreeMap::new(),
    }
}

/// Brings a saved graph's statuses up to date with what really happened.
///
/// A dependency that ended unblocks its dependents; a dependency that failed
/// blocks them. Returns the tasks that just became ready, so the caller can
/// record the unblocking rather than the UI inferring it.
pub fn refresh_statuses(graph: &mut ManagerTaskGraph, satisfied: &BTreeSet<String>) -> Vec<String> {
    let blocked = blocked_by_failure(graph);
    for task in graph.tasks.iter_mut() {
        if blocked.contains(&task.id) && task.status != ManagerTaskStatus::Failed {
            task.status = ManagerTaskStatus::Blocked;
        }
    }

    let newly_ready: Vec<String> = ready_task_ids(graph, satisfied)
        .into_iter()
        .filter(|id| {
            graph.tasks.iter().any(|task| {
                task.id == *id && task.status == ManagerTaskStatus::WaitingForDependency
            })
        })
        .collect();

    for task in graph.tasks.iter_mut() {
        if newly_ready.contains(&task.id) {
            task.status = ManagerTaskStatus::Ready;
        }
    }
    newly_ready
}
