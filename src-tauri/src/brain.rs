//! The CLI Manager Brain: a dedicated Claude Code or Codex CLI session that
//! plans a team, and everything FlagForge AI does to keep its answer honest.
//!
//! Three ideas hold this module together.
//!
//! The first is that the brain is a *planner*, not a controller. It proposes a
//! team; it cannot start a session, send a prompt, or touch a worker terminal.
//! Those all go through the dispatcher that already exists, and this module
//! produces nothing but a `ManagerTaskGraph` for it to be given.
//!
//! The second is that the proposal is untrusted input. It arrives from a model,
//! through a file or a terminal stream, and is treated exactly like anything
//! else crossing a boundary: checked for shape, for ownership, for safety, and
//! then reconciled against the deterministic Manager, which stays the policy.
//!
//! The third is that the user's own signed-in CLI is the only thing that runs.
//! Nothing here reads an authentication file, holds a token, or falls back to a
//! paid API — if no CLI is ready, the deterministic Manager plans instead.

use crate::classify::{ModelTier, TaskClassification};
use crate::context::ProjectContext;
use crate::manager::{
    BudgetPreference, ManagerConstraints, ManagerRequest, ManagerRole, ManagerTaskGraph,
    WorkspaceCapacity,
};
use crate::models::{ProposalTransport, ReasoningLevel};
use crate::runtime::{RuntimeDetection, RuntimeReadiness, RUNTIME_CLAUDE_CODE, RUNTIME_CODEX_CLI};
use crate::store::now_millis;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The schema version of the proposal contract. A proposal that does not name
/// exactly this is refused rather than guessed at.
pub const PROPOSAL_SCHEMA_VERSION: u32 = 1;

/// The most a proposal file may be. A model that writes more than this has not
/// written a team plan.
pub const MAX_PROPOSAL_BYTES: u64 = 512 * 1024;

/// How many times a Manager may be re-run for one request before FlagForge AI
/// stops and asks the user what to do. Bounded, so a failing CLI cannot loop.
pub const MAX_BRAIN_ATTEMPTS: u32 = 3;

/// How many rounds of clarifying questions are allowed before FlagForge AI
/// insists on either proceeding with stated assumptions or falling back.
pub const MAX_QUESTION_ROUNDS: u32 = 2;

/// Markers around the JSON answer, for the CLI that has no way to write a file.
/// Both carry the request id, so one request's stream can never be read as
/// another's answer.
pub fn start_marker(request_id: &str) -> String {
    format!("<<<PROOFSTACK_PROPOSAL {request_id}>>>")
}

pub fn end_marker(request_id: &str) -> String {
    format!("<<<END_PROOFSTACK_PROPOSAL {request_id}>>>")
}

/* --- settings --- */

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagerIntelligence {
    /// Prefer a ready CLI, fall back to the other, then to deterministic.
    #[default]
    Automatic,
    ClaudeCode,
    CodexCli,
    /// The keyword-and-policy Manager only. Always available, always offline.
    DeterministicOnly,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagerModelPreference {
    #[default]
    Automatic,
    Economy,
    Balanced,
    Advanced,
}

/* --- the brain session --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagerBrainSessionStatus {
    Planned,
    Starting,
    /// The CLI wants a login. FlagForge AI shows this and does nothing about it.
    AuthenticationRequired,
    WaitingForCli,
    Ready,
    Analyzing,
    AwaitingProposal,
    ProposalReceived,
    InvalidProposal,
    /// The proposal asked the user something that changes the plan.
    NeedsUserInput,
    UsageLimitReached,
    Failed,
    Ended,
    Cancelled,
}

impl ManagerBrainSessionStatus {
    /// Whether this is a resting state — nothing more will happen without the
    /// user. Used to stop polling rather than to claim success.
    pub fn is_settled(self) -> bool {
        matches!(
            self,
            ManagerBrainSessionStatus::ProposalReceived
                | ManagerBrainSessionStatus::InvalidProposal
                | ManagerBrainSessionStatus::NeedsUserInput
                | ManagerBrainSessionStatus::UsageLimitReached
                | ManagerBrainSessionStatus::AuthenticationRequired
                | ManagerBrainSessionStatus::Failed
                | ManagerBrainSessionStatus::Ended
                | ManagerBrainSessionStatus::Cancelled
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrainFailureCode {
    RuntimeNotReady,
    LaunchRefused,
    AuthenticationRequired,
    UsageLimit,
    NoProposalProduced,
    ProposalTooLarge,
    ProposalNotJson,
    ProposalRejected,
    ProcessExited,
    ContextTooLarge,
    ManagerModifiedProject,
    Cancelled,
}

/// One dedicated planning session. Never a worker, and never reused as one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerBrainSession {
    pub id: String,
    pub manager_request_id: String,
    pub workspace_configuration_id: String,
    pub project_id: String,
    pub runtime_id: String,
    /// The PTY session, once one exists.
    pub runtime_session_id: Option<String>,
    /// Always `None`: the Manager does not occupy one of the workspace's panes.
    pub terminal_configuration_id: Option<String>,
    pub status: ManagerBrainSessionStatus,
    pub transport: ProposalTransport,
    pub requested_model_recommendation: Option<String>,
    pub requested_model_tier: ModelTier,
    pub requested_reasoning_level: Option<ReasoningLevel>,
    /// What Rust really put on the command line. `None` means the CLI chose.
    pub confirmed_launch_model: Option<String>,
    pub attempt: u32,
    pub question_round: u32,
    pub started_at: u64,
    pub ready_at: Option<u64>,
    pub proposal_received_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub failure_code: Option<BrainFailureCode>,
    pub failure_summary: Option<String>,
    /// The Git head and dirty state before planning, so unrelated changes are
    /// never blamed on the Manager and the Manager's are never missed.
    pub git_baseline: Option<GitBaseline>,
    pub launch_notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitBaseline {
    pub is_repository: bool,
    pub head: Option<String>,
    pub dirty: bool,
    pub changed_paths: Vec<String>,
}

/* --- runtime selection --- */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainRuntimeChoice {
    /// `None` means deterministic planning, which is always available.
    pub runtime_id: Option<String>,
    pub reason: String,
    /// The other ready CLI, if there is one. Offered on failure, never taken
    /// silently.
    pub alternative_runtime_id: Option<String>,
    pub authentication_may_be_required: bool,
}

fn ready_ids(runtimes: &[RuntimeDetection]) -> Vec<String> {
    runtimes
        .iter()
        .filter(|entry| entry.readiness == RuntimeReadiness::Ready)
        .map(|entry| entry.runtime_id.clone())
        .collect()
}

/// Which CLI, if any, should be the Manager.
///
/// `excluded` holds runtimes that already failed for this request, so a retry
/// offers the other one rather than the one that just failed — and the reason
/// says so, because switching silently would hide a problem worth seeing.
pub fn select_brain_runtime(
    intelligence: ManagerIntelligence,
    runtimes: &[RuntimeDetection],
    excluded: &[String],
) -> BrainRuntimeChoice {
    let ready: Vec<String> = ready_ids(runtimes)
        .into_iter()
        .filter(|id| !excluded.contains(id))
        .collect();

    let authentication_may_be_required = runtimes.iter().any(|entry| {
        entry.readiness == RuntimeReadiness::AuthenticationRequired
            || entry.authentication_status
                == crate::runtime::RuntimeAuthenticationStatus::Unsupported
    });

    let choose = |id: &str, reason: &str| BrainRuntimeChoice {
        runtime_id: Some(id.to_string()),
        reason: reason.to_string(),
        alternative_runtime_id: ready.iter().find(|other| *other != id).cloned(),
        authentication_may_be_required,
    };

    match intelligence {
        ManagerIntelligence::DeterministicOnly => BrainRuntimeChoice {
            runtime_id: None,
            reason: "You chose FlagForge AI's own planner. No CLI session is started.".to_string(),
            alternative_runtime_id: None,
            authentication_may_be_required: false,
        },
        ManagerIntelligence::ClaudeCode | ManagerIntelligence::CodexCli => {
            let wanted = if intelligence == ManagerIntelligence::ClaudeCode {
                RUNTIME_CLAUDE_CODE
            } else {
                RUNTIME_CODEX_CLI
            };
            if ready.iter().any(|id| id == wanted) {
                choose(wanted, "You chose this CLI and it is ready.")
            } else if excluded.iter().any(|id| id == wanted) {
                // Never switched behind the user's back: the reason names the
                // failure that caused it.
                match ready.first() {
                    Some(other) => choose(
                        other,
                        "The CLI you chose could not plan this request, so FlagForge AI is offering the other one.",
                    ),
                    None => BrainRuntimeChoice {
                        runtime_id: None,
                        reason: "The CLI you chose could not plan this request and no other is ready. FlagForge AI's own planner will be used."
                            .to_string(),
                        alternative_runtime_id: None,
                        authentication_may_be_required,
                    },
                }
            } else {
                BrainRuntimeChoice {
                    runtime_id: None,
                    reason: "The CLI you chose is not ready. Check it in Settings, or use FlagForge AI's own planner."
                        .to_string(),
                    alternative_runtime_id: ready.first().cloned(),
                    authentication_may_be_required,
                }
            }
        }
        ManagerIntelligence::Automatic => {
            // Claude Code first: it is the runtime whose reasoning control
            // FlagForge AI can actually set, which matters most for planning.
            if ready.iter().any(|id| id == RUNTIME_CLAUDE_CODE) {
                choose(
                    RUNTIME_CLAUDE_CODE,
                    "Ready, and FlagForge AI can ask it to think harder for planning.",
                )
            } else if ready.iter().any(|id| id == RUNTIME_CODEX_CLI) {
                choose(RUNTIME_CODEX_CLI, "The ready CLI on this machine.")
            } else {
                BrainRuntimeChoice {
                    runtime_id: None,
                    reason: if excluded.is_empty() {
                        "No coding-agent CLI is ready, so FlagForge AI's own planner is used. No API key is needed either way."
                            .to_string()
                    } else {
                        "Every ready CLI has already failed on this request, so FlagForge AI's own planner is used."
                            .to_string()
                    },
                    alternative_runtime_id: None,
                    authentication_may_be_required,
                }
            }
        }
    }
}

/// The tier the Manager itself should plan at.
///
/// Planning is the one place where paying for a stronger model is usually worth
/// it, but not for a one-line change — economy stays reachable for the small,
/// low-risk requests it suits.
pub fn brain_tier(
    preference: ManagerModelPreference,
    classification: &TaskClassification,
    context_chars: usize,
) -> (ModelTier, Vec<String>) {
    let mut reasons = Vec::new();
    let tier = match preference {
        ManagerModelPreference::Economy => {
            reasons.push("You chose the economy tier for planning.".to_string());
            ModelTier::Economy
        }
        ManagerModelPreference::Balanced => {
            reasons.push("You chose the balanced tier for planning.".to_string());
            ModelTier::Balanced
        }
        ManagerModelPreference::Advanced => {
            reasons.push("You chose the advanced tier for planning.".to_string());
            ModelTier::Advanced
        }
        ManagerModelPreference::Automatic => {
            if classification.touches_sensitive_area {
                reasons.push(
                    "The request touches a sensitive area, so planning gets the strongest tier."
                        .to_string(),
                );
                ModelTier::Advanced
            } else if classification.complexity == crate::classify::TaskComplexity::High
                || context_chars > 120_000
            {
                reasons.push("A broad request, so planning gets the strongest tier.".to_string());
                ModelTier::Advanced
            } else if classification.complexity == crate::classify::TaskComplexity::Low
                && classification.confidence >= 0.7
            {
                reasons.push("A small, low-risk request: planning does not need much.".to_string());
                ModelTier::Economy
            } else {
                reasons.push("An ordinary planning job.".to_string());
                ModelTier::Balanced
            }
        }
    };
    (tier, reasons)
}

/// How hard the Manager is asked to think.
///
/// Planning, debugging and orchestration are exactly the work that rewards
/// effort, so ordinary conversations get the high setting even on the balanced
/// model — a stronger *model* costs more than a longer *think*, and this is the
/// cheaper of the two levers. Only a request small enough to have landed on the
/// economy tier drops to medium.
pub fn brain_effort(tier: ModelTier) -> ReasoningLevel {
    match tier {
        // Small and obvious. Still not "low": a plan is worth a moment's thought.
        ModelTier::Economy => ReasoningLevel::Medium,
        ModelTier::Balanced | ModelTier::Advanced => ReasoningLevel::High,
    }
}

/* --- the context package --- */

/// Directory names never described to the Manager, whatever else is true.
const EXCLUDED_DIRECTORIES: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    "vendor",
    "Pods",
    ".venv",
    "venv",
    "__pycache__",
    ".cargo",
    ".gradle",
    ".idea",
    ".vscode-test",
    "coverage",
    ".turbo",
    ".cache",
    ".ssh",
    ".gnupg",
    ".aws",
    ".config",
    "Library",
    ".claude",
    ".codex",
];

/// Extensions whose contents are never useful and often enormous or secret.
const EXCLUDED_EXTENSIONS: &[&str] = &[
    "pem",
    "key",
    "p12",
    "pfx",
    "jks",
    "keystore",
    "crt",
    "cer",
    "der",
    "asc",
    "gpg",
    "kdbx",
    "sqlite",
    "db",
    "bin",
    "exe",
    "dll",
    "dylib",
    "so",
    "a",
    "o",
    "wasm",
    "zip",
    "tar",
    "gz",
    "bz2",
    "xz",
    "7z",
    "rar",
    "dmg",
    "iso",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "ico",
    "mp4",
    "mov",
    "mp3",
    "wav",
    "pdf",
    "ttf",
    "otf",
    "woff",
    "woff2",
    "safetensors",
    "gguf",
    "ckpt",
    "pt",
    "pth",
    "onnx",
    "h5",
    "npz",
    "lock",
];

/// Whether this path may be named to the Manager at all.
///
/// Filenames only ever leave as *names*, never contents — but a name is enough
/// to be worth excluding when it is `.env.production` or `id_rsa`, so the same
/// secret test the context builder uses applies here too.
pub fn is_excluded_path(relative: &str) -> bool {
    let path = Path::new(relative);

    if path.is_absolute() {
        return true;
    }
    for component in path.components() {
        match component {
            std::path::Component::Normal(segment) => {
                let name = segment.to_string_lossy();
                if EXCLUDED_DIRECTORIES.contains(&name.as_ref()) {
                    return true;
                }
                if crate::context::is_secret_name(&name) {
                    return true;
                }
            }
            // Anything that is not a plain name — `..`, a root, a prefix — is a
            // way out of the project and is never described.
            _ => return true,
        }
    }

    path.extension()
        .map(|extension| {
            EXCLUDED_EXTENSIONS.contains(&extension.to_string_lossy().to_lowercase().as_str())
        })
        .unwrap_or(false)
}

/// Bounds on what the Manager is told. A request that would exceed them is
/// summarised deterministically and told that it was.
pub const MAX_CONTEXT_FILES: usize = 40;
pub const MAX_CONTEXT_CHARS: usize = 24 * 1024;

fn measure(package: &ManagerContextPackage) -> usize {
    serde_json::to_string(package)
        .map(|text| text.len())
        .unwrap_or(usize::MAX)
}
pub const MAX_TREE_ENTRIES: usize = 120;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSummary {
    pub runtime_id: String,
    pub display_name: String,
    pub ready: bool,
    pub version: Option<String>,
    /// What FlagForge AI may actually name to this CLI. Empty means "its default".
    pub selectable_model_ids: Vec<String>,
    pub supports_reasoning_level: bool,
}

/// Everything the Manager Brain is told, and nothing else.
///
/// Deliberately a value type with no file handles and no paths outside the
/// project: what is here is what is serialised into the planning prompt, so
/// anything that must not leave the machine must not be here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerContextPackage {
    pub schema_version: u32,
    pub request_id: String,
    pub project_id: String,
    pub workspace_id: String,
    pub project_name: String,
    pub canonical_project_path: String,
    pub user_request: String,
    pub user_constraints: ManagerConstraints,
    pub user_answers: Vec<UserAnswer>,
    pub maximum_agents: Option<usize>,
    pub budget_preference: BudgetPreference,
    pub project_type: String,
    pub detected_languages: Vec<String>,
    pub important_frameworks: Vec<String>,
    pub relevant_files: Vec<ContextFile>,
    pub project_tree_summary: Vec<String>,
    pub package_manifest_summary: Vec<String>,
    pub existing_test_commands: Vec<String>,
    pub existing_build_commands: Vec<String>,
    pub current_git_branch: Option<String>,
    pub working_tree_status: String,
    pub available_runtimes: Vec<RuntimeSummary>,
    pub terminal_capacity: usize,
    pub total_terminals: usize,
    pub concurrency_limit: usize,
    pub deterministic_classification: TaskClassification,
    pub deterministic_agent_count: usize,
    pub sensitive_areas: Vec<String>,
    pub excluded_paths_note: String,
    pub context_warnings: Vec<String>,
    /// True when the project did not fit the bounds above. The Manager is told,
    /// so it can say its plan is partial rather than pretending otherwise.
    pub context_is_partial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextFile {
    pub relative_path: String,
    pub language: Option<String>,
    pub size_bytes: u64,
    pub why_relevant: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserAnswer {
    pub question: String,
    pub answer: String,
    pub answered_at: u64,
}

/// What is persisted about a context package. The package itself is not kept:
/// it is derived from the project, and storing a copy would mean storing file
/// names and shapes long after the request they were gathered for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerContextPackageMetadata {
    pub manager_request_id: String,
    pub schema_version: u32,
    pub file_count: usize,
    pub character_count: usize,
    pub excluded_path_count: usize,
    pub context_is_partial: bool,
    pub warnings: Vec<String>,
    pub built_at: u64,
}

#[allow(clippy::too_many_arguments)]
pub fn build_context_package(
    request: &ManagerRequest,
    context: &ProjectContext,
    classification: &TaskClassification,
    capacity: &WorkspaceCapacity,
    runtimes: &[RuntimeDetection],
    answers: &[UserAnswer],
    deterministic_agent_count: usize,
) -> (ManagerContextPackage, ManagerContextPackageMetadata) {
    let mut warnings = context.context_warnings.clone();
    let mut excluded = 0_usize;

    let relevant_files: Vec<ContextFile> = context
        .relevant_files
        .iter()
        .filter(|file| {
            let keep = !is_excluded_path(&file.relative_path);
            if !keep {
                excluded += 1;
            }
            keep
        })
        .take(MAX_CONTEXT_FILES)
        .map(|file| ContextFile {
            relative_path: file.relative_path.clone(),
            language: file.language.clone(),
            size_bytes: file.size_bytes,
            why_relevant: file.reasons.clone(),
        })
        .collect();

    let mut tree: Vec<String> = context
        .limited_file_tree
        .iter()
        .map(|entry| entry.path.clone())
        .filter(|path| {
            let keep = !is_excluded_path(path);
            if !keep {
                excluded += 1;
            }
            keep
        })
        .take(MAX_TREE_ENTRIES)
        .collect();
    tree.sort();
    tree.dedup();

    let manifests: Vec<String> = context
        .important_files
        .iter()
        .filter(|path| !is_excluded_path(path))
        .take(12)
        .cloned()
        .collect();

    let available_runtimes: Vec<RuntimeSummary> = runtimes
        .iter()
        .map(|entry| {
            let models: Vec<String> = crate::models::catalog()
                .into_iter()
                .filter(|model| model.runtime_id == entry.runtime_id && model.supported)
                .map(|model| model.stable_model_id)
                .collect();
            RuntimeSummary {
                runtime_id: entry.runtime_id.clone(),
                display_name: entry.display_name.clone(),
                ready: entry.readiness == RuntimeReadiness::Ready,
                version: entry.version.clone(),
                supports_reasoning_level: !models.is_empty(),
                selectable_model_ids: models,
            }
        })
        .collect();

    let partial = context.tree_truncated
        || context.context_limit_reached
        || context.relevant_files.len() > relevant_files.len()
        || context.is_large_project;
    if partial {
        warnings.push(
            "FlagForge AI sent a summary rather than the whole project, so this plan is a starting point."
                .to_string(),
        );
    }

    let package = ManagerContextPackage {
        schema_version: PROPOSAL_SCHEMA_VERSION,
        request_id: request.id.clone(),
        project_id: request.project_id.clone(),
        workspace_id: request.workspace_configuration_id.clone(),
        project_name: context.project_name.clone(),
        canonical_project_path: context.project_path.clone(),
        user_request: request.user_request.clone(),
        user_constraints: request.constraints.clone(),
        user_answers: answers.to_vec(),
        maximum_agents: request.maximum_agents,
        budget_preference: request.user_budget_preference,
        project_type: if context.languages.is_empty() {
            "unknown".to_string()
        } else {
            context.languages.join(" + ")
        },
        detected_languages: context.languages.clone(),
        important_frameworks: context.frameworks.clone(),
        relevant_files,
        project_tree_summary: tree,
        package_manifest_summary: manifests,
        existing_test_commands: context.likely_test_commands.clone(),
        existing_build_commands: context.likely_build_commands.clone(),
        current_git_branch: context.git.current_branch.clone(),
        working_tree_status: if !context.git.is_repository {
            "not a Git repository".to_string()
        } else if context.git.has_uncommitted_changes {
            "uncommitted changes present".to_string()
        } else {
            "clean".to_string()
        },
        available_runtimes,
        terminal_capacity: capacity.available_terminals,
        total_terminals: capacity.total_terminals,
        concurrency_limit: capacity.maximum_concurrent,
        deterministic_classification: classification.clone(),
        deterministic_agent_count,
        sensitive_areas: classification.sensitive_areas.clone(),
        excluded_paths_note:
            "Dependency folders, build output, binaries, VCS internals, credentials, key material and environment files were excluded and are not described here."
                .to_string(),
        context_warnings: warnings.clone(),
        context_is_partial: partial,
    };

    // Trim to the ceiling by dropping the least informative parts first: tree
    // entries, then the tail of the relevant-file list. Never a mid-structure
    // cut, and never silent — `context_is_partial` says it happened.
    let mut package = package;
    let mut serialized = measure(&package);
    while serialized > MAX_CONTEXT_CHARS && !package.project_tree_summary.is_empty() {
        let keep = package.project_tree_summary.len() / 2;
        package.project_tree_summary.truncate(keep);
        package.context_is_partial = true;
        serialized = measure(&package);
    }
    while serialized > MAX_CONTEXT_CHARS && package.relevant_files.len() > 1 {
        package.relevant_files.pop();
        package.context_is_partial = true;
        serialized = measure(&package);
    }
    if package.context_is_partial && !partial {
        package.context_warnings.push(
            "The project did not fit in one planning request, so FlagForge AI sent a summary."
                .to_string(),
        );
        warnings = package.context_warnings.clone();
    }

    let metadata = ManagerContextPackageMetadata {
        manager_request_id: request.id.clone(),
        schema_version: PROPOSAL_SCHEMA_VERSION,
        file_count: package.relevant_files.len(),
        character_count: serialized,
        excluded_path_count: excluded,
        context_is_partial: package.context_is_partial,
        warnings,
        built_at: now_millis(),
    };

    (package, metadata)
}

/* --- the planning prompt --- */

/// The roles a proposal may name. Anything else is normalised or refused.
pub const ALLOWED_CLI_ROLES: &[&str] = &[
    "planner",
    "researcher",
    "generalBuilder",
    "frontendBuilder",
    "backendBuilder",
    "integrationAgent",
    "tester",
    "reviewer",
    "securityReviewer",
    "migrationSpecialist",
];

/// The planning assignment sent to the Manager CLI.
///
/// Every rule the milestone requires is stated to the model, but none of them
/// is *relied on*: each has a matching check in [`validate_proposal`], because a
/// rule in a prompt is a request and a rule in Rust is a guarantee.
pub fn render_planning_prompt(
    package: &ManagerContextPackage,
    transport: ProposalTransport,
    proposal_path: &Path,
) -> String {
    let delivery = match transport {
        ProposalTransport::OutputFile => format!(
            "Your final message must be the JSON document and nothing else. It will be written to {}.",
            proposal_path.display()
        ),
        ProposalTransport::CapturedStdout => format!(
            "Return the JSON document as your final answer, wrapped exactly like this:\n{}\n{{ ...the JSON... }}\n{}",
            start_marker(&package.request_id),
            end_marker(&package.request_id),
        ),
    };

    let context_json = serde_json::to_string_pretty(package).unwrap_or_else(|_| "{}".to_string());

    format!(
        "ROLE\n\
         You are the planning Manager for a FlagForge AI workspace. You are not an implementation agent.\n\n\
         Analyse the request and project context below, choose the smallest useful team, create a\n\
         dependency-safe task graph, and write one focused prompt for each selected agent.\n\n\
         RULES\n\
         - Do not edit, create or delete any project file.\n\
         - Do not run destructive commands. Do not run builds, tests or installs.\n\
         - Do not launch other agents. You cannot start sessions; FlagForge AI does that after the user approves.\n\
         - Do not approve or request any permission.\n\
         - Do not use more agents merely because terminals are free. Unused terminals are the normal outcome.\n\
         - Prefer ONE stronger agent for a hard but tightly scoped task.\n\
         - Use several agents only for genuinely separable responsibilities.\n\
         - At most {capacity} agents. Never more.\n\
         - Do not invent models or runtimes. Use only the runtime ids and model ids listed in availableRuntimes.\n\
         - Two agents that may write the same files must not both have canRunInParallel true. Make one depend on the other.\n\
         - Every assignment needs a measurable acceptance criterion and a stated way to verify it.\n\
         - Do not claim anything is complete, verified or proven. Nothing has run yet.\n\
         - Do not include chain-of-thought, hidden reasoning or a scratchpad. Give short decision reasons only.\n\
         - Say plainly what you are unsure about in `uncertainties`, and ask in `userQuestions` only when the answer\n\
           would change the architecture or the scope. Do not ask about things you can decide yourself.\n\
         - Return only the JSON document described by the schema. No prose before or after it.\n\n\
         AGENT PROMPTS\n\
         Each generatedPrompt is sent verbatim to a coding-agent CLI working in this project. It must contain the\n\
         sections ROLE, OBJECTIVE, YOUR SCOPE, DO NOT CHANGE, ACCEPTANCE CRITERIA, VERIFICATION and DELIVERABLE.\n\
         It must tell the agent not to claim success without verifying it. It must never ask an agent to bypass a\n\
         permission prompt, disable a safeguard, read credentials, or pass command-line flags to another tool.\n\n\
         PROJECT CONTEXT\n\
         This is everything you get. You are running in a scratch folder, not in the project, and\n\
         you have no file access — plan from what is below and say plainly in `uncertainties` what\n\
         you could not check.\n\
         {context_json}\n\n\
         USER REQUEST\n\
         {request}\n\n\
         OUTPUT\n\
         {delivery}\n\
         Set schemaVersion to {schema_version} and requestId to exactly \"{request_id}\".",
        capacity = package.terminal_capacity.max(1),
        context_json = context_json,
        request = package.user_request,
        delivery = delivery,
        schema_version = PROPOSAL_SCHEMA_VERSION,
        request_id = package.request_id,
    )
}

/// The JSON Schema handed to both CLIs' structured-output flags.
///
/// Composed from parts rather than one literal: the nesting is deep enough that
/// a single macro invocation does not expand, and pieces are easier to keep in
/// step with [`CliManagerProposal`] anyway.
pub fn proposal_schema() -> serde_json::Value {
    use serde_json::json;

    let string = json!({ "type": "string" });
    let strings = json!({ "type": "array", "items": { "type": "string" } });
    let tier = json!({ "enum": ["economy", "balanced", "advanced"] });
    let level = json!({ "enum": ["low", "medium", "high"] });

    let assignment_properties = json!({
        "id": string,
        "title": string,
        "role": { "enum": ALLOWED_CLI_ROLES },
        "objective": string,
        "whyNeeded": string,
        "dependencies": strings,
        "canRunInParallel": { "type": "boolean" },
        "writable": { "type": "boolean" },
        "allowedScope": strings,
        "prohibitedScope": strings,
        "relevantFiles": strings,
        "estimatedFiles": { "type": "integer", "minimum": 0 },
        "estimatedComplexity": level,
        "runtimeRecommendation": string,
        "runtimeReason": string,
        "modelTierRecommendation": tier,
        "reasoningLevelRecommendation": level,
        "modelReason": string,
        "fallbackRuntime": string,
        "fallbackModelTier": tier,
        "acceptanceCriteria": strings,
        "verificationRequirements": strings,
        "expectedDeliverables": strings,
        "generatedPrompt": string
    });

    let assignment = json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "id", "title", "role", "objective", "whyNeeded", "writable",
            "allowedScope", "acceptanceCriteria", "verificationRequirements",
            "expectedDeliverables", "generatedPrompt"
        ],
        "properties": assignment_properties
    });

    let edge = json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["from", "to"],
        "properties": { "from": string, "to": string }
    });

    let properties = json!({
        "schemaVersion": { "type": "integer" },
        "requestId": string,
        "proposalId": string,
        "summary": string,
        "complexity": level,
        "riskLevel": level,
        "confidence": { "type": "number", "minimum": 0, "maximum": 1 },
        "recommendedAgentCount": { "type": "integer", "minimum": 1 },
        "minimumUsefulAgents": { "type": "integer", "minimum": 1 },
        "maximumUsefulAgents": { "type": "integer", "minimum": 1 },
        "unusedTerminalCount": { "type": "integer", "minimum": 0 },
        "teamSizeReasons": strings,
        "rejectedExtraAgentReasons": strings,
        "assumptions": strings,
        "uncertainties": strings,
        "userQuestions": strings,
        "sharedFolderRisk": string,
        "requiresSharedFolderAcknowledgement": { "type": "boolean" },
        "overallAcceptanceCriteria": strings,
        "overallVerificationPlan": strings,
        "dependencyEdges": { "type": "array", "items": edge },
        "assignments": { "type": "array", "minItems": 1, "items": assignment }
    });

    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "schemaVersion", "requestId", "proposalId", "summary", "complexity",
            "riskLevel", "confidence", "recommendedAgentCount", "teamSizeReasons",
            "assignments"
        ],
        "properties": properties
    })
}

/* --- the proposal itself --- */

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliManagerAssignment {
    pub id: String,
    pub title: String,
    pub role: String,
    pub objective: String,
    pub why_needed: String,
    pub dependencies: Vec<String>,
    pub can_run_in_parallel: bool,
    pub writable: bool,
    pub allowed_scope: Vec<String>,
    pub prohibited_scope: Vec<String>,
    pub relevant_files: Vec<String>,
    pub estimated_files: usize,
    pub estimated_complexity: Option<String>,
    pub runtime_recommendation: Option<String>,
    pub runtime_reason: String,
    pub model_tier_recommendation: Option<String>,
    pub reasoning_level_recommendation: Option<String>,
    pub model_reason: String,
    pub fallback_runtime: Option<String>,
    pub fallback_model_tier: Option<String>,
    pub acceptance_criteria: Vec<String>,
    pub verification_requirements: Vec<String>,
    pub expected_deliverables: Vec<String>,
    pub generated_prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DependencyEdge {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliManagerProposal {
    pub schema_version: u32,
    pub request_id: String,
    pub proposal_id: String,
    pub summary: String,
    pub complexity: Option<String>,
    pub risk_level: Option<String>,
    pub confidence: f32,
    pub recommended_agent_count: usize,
    pub minimum_useful_agents: usize,
    pub maximum_useful_agents: usize,
    pub unused_terminal_count: usize,
    pub team_size_reasons: Vec<String>,
    pub rejected_extra_agent_reasons: Vec<String>,
    pub assumptions: Vec<String>,
    pub uncertainties: Vec<String>,
    pub user_questions: Vec<String>,
    pub shared_folder_risk: String,
    pub requires_shared_folder_acknowledgement: bool,
    pub assignments: Vec<CliManagerAssignment>,
    pub dependency_edges: Vec<DependencyEdge>,
    pub overall_acceptance_criteria: Vec<String>,
    pub overall_verification_plan: Vec<String>,
}

/// One stored version of a proposal. A regeneration adds a version rather than
/// replacing the last one, so what was proposed before stays inspectable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CliManagerProposalVersion {
    pub manager_request_id: String,
    pub version: u32,
    pub brain_session_id: String,
    pub runtime_id: String,
    pub proposal: CliManagerProposal,
    pub validation: CliProposalValidationResult,
    pub comparison: ManagerProposalComparison,
    pub created_at: u64,
}

/* --- events --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManagerBrainEventType {
    BrainRuntimeSelected,
    BrainSessionRequested,
    BrainSessionStarted,
    BrainAuthenticationRequired,
    ContextPackageBuilt,
    PlanningRequestSent,
    ProposalDetected,
    ProposalValidated,
    ProposalRejected,
    ProposalRepaired,
    QuestionsRaised,
    QuestionsAnswered,
    DeterministicFallbackUsed,
    BrainProjectChanged,
    BrainSessionEnded,
    BrainCancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerBrainEvent {
    pub id: String,
    pub manager_request_id: String,
    pub brain_session_id: Option<String>,
    pub event_type: ManagerBrainEventType,
    pub message: String,
    pub created_at: u64,
}

pub fn brain_event(
    request_id: &str,
    session_id: Option<&str>,
    event_type: ManagerBrainEventType,
    message: impl Into<String>,
    index: usize,
) -> ManagerBrainEvent {
    ManagerBrainEvent {
        id: format!("bev_{}_{index}", now_millis()),
        manager_request_id: request_id.to_string(),
        brain_session_id: session_id.map(str::to_string),
        event_type,
        message: message.into(),
        created_at: now_millis(),
    }
}

/* --- validation and comparison live in the child modules --- */

mod reconcile;
pub mod validate;

pub use reconcile::{reconcile, ManagerProposalComparison};
pub use validate::{
    extract_marked_json, parse_proposal, read_proposal_file, request_directory,
    CliProposalValidationResult, ProposalExpectations, ProposalFileState,
};

/// Everything `manager_brain_state` hands the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerBrainView {
    pub session: Option<ManagerBrainSession>,
    pub versions: Vec<CliManagerProposalVersion>,
    pub events: Vec<ManagerBrainEvent>,
    /// The graph the user reviews, whether it came from a CLI or from the
    /// deterministic planner.
    pub graph: Option<ManagerTaskGraph>,
    pub questions: Vec<String>,
    pub can_retry: bool,
    pub can_fall_back: bool,
}

/// The roles the deterministic Manager understands, keyed by every spelling a
/// CLI might plausibly return. Anything not here is refused rather than mapped
/// to something privileged by accident.
pub fn normalize_role(raw: &str) -> Option<ManagerRole> {
    // Punctuation and case are noise — `security_reviewer`, `Security Reviewer`
    // and `securityReviewer` all mean the same thing. Anything outside ASCII is
    // not noise: a zero-width space or a Cyrillic lookalike is a name chosen to
    // read as one role and match another, so it is refused rather than squashed.
    if !raw.is_ascii() {
        return None;
    }
    let squashed: String = raw
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();

    Some(match squashed.as_str() {
        "planner" => ManagerRole::Planner,
        "researcher" | "research" | "analyst" => ManagerRole::Researcher,
        "generalbuilder" | "builder" | "implementer" | "developer" => ManagerRole::GeneralBuilder,
        "frontendbuilder" | "frontend" | "uibuilder" => ManagerRole::FrontendBuilder,
        "backendbuilder" | "backend" => ManagerRole::BackendBuilder,
        "integrationagent" | "integration" | "integrator" => ManagerRole::IntegrationAgent,
        "tester" | "test" | "qa" => ManagerRole::Tester,
        "reviewer" | "review" | "codereviewer" => ManagerRole::Reviewer,
        "securityreviewer" | "security" | "securityauditor" => ManagerRole::SecurityReviewer,
        // FlagForge AI has no migration role of its own; a migration is a backend
        // build with stronger proof requirements, which reconciliation adds.
        "migrationspecialist" | "migration" => ManagerRole::BackendBuilder,
        _ => return None,
    })
}

pub fn normalize_tier(raw: Option<&str>) -> Option<ModelTier> {
    Some(match raw?.to_ascii_lowercase().as_str() {
        "economy" | "cheap" | "fast" => ModelTier::Economy,
        "balanced" | "standard" | "medium" => ModelTier::Balanced,
        "advanced" | "strong" | "high" | "max" => ModelTier::Advanced,
        _ => return None,
    })
}

pub fn normalize_reasoning(raw: Option<&str>) -> Option<ReasoningLevel> {
    Some(match raw?.to_ascii_lowercase().as_str() {
        "low" | "minimal" => ReasoningLevel::Low,
        "medium" | "moderate" => ReasoningLevel::Medium,
        "high" | "xhigh" | "max" => ReasoningLevel::High,
        _ => return None,
    })
}

/// Whether a Manager session left the project different from how it found it.
///
/// FlagForge AI asks the CLI not to edit and uses each CLI's own read-only
/// setting, but it does not claim those are airtight — so the working tree is
/// compared against the baseline and the user is told, rather than trusted to
/// have been protected.
pub fn project_changed_during_planning(
    baseline: &GitBaseline,
    now: &crate::git::GitContext,
) -> Option<String> {
    if !baseline.is_repository || !now.is_repository {
        return None;
    }
    let before: BTreeSet<&String> = baseline.changed_paths.iter().collect();
    let after: BTreeSet<String> = now
        .changed_files_preview
        .iter()
        .map(|file| file.path.clone())
        .collect();
    let new_paths: Vec<String> = after
        .into_iter()
        .filter(|path| !before.contains(path))
        .collect();

    if new_paths.is_empty() {
        return None;
    }
    Some(format!(
        "The project changed while the Manager was planning: {}. FlagForge AI has not touched these and will not revert anything without you.",
        new_paths
            .iter()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Where one request's files live, under FlagForge AI's own app-data folder.
pub fn manager_root(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("manager")
}

#[cfg(test)]
mod tests;
