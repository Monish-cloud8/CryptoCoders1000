//! Turning a validated CLI proposal into a plan FlagForge AI is willing to run.
//!
//! The CLI is the better reader of an unusual request; the deterministic
//! Manager is the better judge of what is safe. So the proposal supplies the
//! shape — how many agents, what each is for, what to say to it — and the
//! deterministic layer keeps the last word on capacity, security roles,
//! runtimes, models and overlapping writers.
//!
//! Nothing is changed quietly. Every override lands in `reconciliation_actions`
//! as a sentence the user reads before approving.

use super::{
    normalize_reasoning, normalize_role, normalize_tier, CliManagerProposal,
    CliProposalValidationResult,
};
use crate::classify::{ModelTier, TaskClassification, TaskComplexity};
use crate::manager::{
    check_prompt, repair_prompt, AgentModelDecision, CriterionAssignment, ManagerProposal,
    ManagerRequest, ManagerRole, ManagerTask, ManagerTaskGraph, ManagerTaskStatus,
    RuntimeRoutingDecision, WorkspaceCapacity,
};
use crate::models::model_for_tier;
use crate::workspaces::WorkspaceConfiguration;
use serde::{Deserialize, Serialize};

/// What the CLI proposed against what FlagForge AI would have done, and what
/// FlagForge AI did about the difference.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerProposalComparison {
    pub deterministic_agent_count: usize,
    pub cli_agent_count: usize,
    pub major_differences: Vec<String>,
    pub missing_safety_roles: Vec<String>,
    pub unnecessary_roles: Vec<String>,
    pub scope_disagreements: Vec<String>,
    pub dependency_disagreements: Vec<String>,
    pub runtime_disagreements: Vec<String>,
    pub model_tier_disagreements: Vec<String>,
    pub risk_disagreements: Vec<String>,
    /// The overrides, in the words the user is shown.
    pub reconciliation_actions: Vec<String>,
}

/// The sensitive areas that justify a whole extra agent.
const SECURITY_REVIEW_AREAS: &[&str] = &["authentication", "payments", "secrets", "security"];

pub struct ReconciliationOutcome {
    pub graph: ManagerTaskGraph,
    pub comparison: ManagerProposalComparison,
}

fn complexity_of(raw: Option<&str>, fallback: TaskComplexity) -> TaskComplexity {
    match raw.map(str::to_ascii_lowercase).as_deref() {
        Some("low") => TaskComplexity::Low,
        Some("medium") => TaskComplexity::Medium,
        Some("high") => TaskComplexity::High,
        _ => fallback,
    }
}

/// Builds the plan the user reviews.
///
/// `deterministic` is the plan FlagForge AI would have made on its own. It is not
/// discarded: it decides the ceiling, supplies any security role the CLI left
/// out, and is what the whole thing falls back to when the proposal is unusable.
pub fn reconcile(
    proposal: &CliManagerProposal,
    deterministic: &ManagerProposal,
    request: &ManagerRequest,
    configuration: &WorkspaceConfiguration,
    capacity: &WorkspaceCapacity,
    classification: &TaskClassification,
    validation: &mut CliProposalValidationResult,
) -> ReconciliationOutcome {
    let mut comparison = ManagerProposalComparison {
        deterministic_agent_count: deterministic.graph.tasks.len(),
        cli_agent_count: proposal.assignments.len(),
        ..ManagerProposalComparison::default()
    };

    if comparison.cli_agent_count != comparison.deterministic_agent_count {
        comparison.major_differences.push(format!(
            "The Manager proposed {} agent{}; FlagForge AI's own planner would have used {}.",
            comparison.cli_agent_count,
            if comparison.cli_agent_count == 1 {
                ""
            } else {
                "s"
            },
            comparison.deterministic_agent_count,
        ));
    }

    // Panes with a ready runtime, handed out once each.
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

    // The deterministic builder's runtime, so review can be pushed elsewhere
    // when the CLI did not think to.
    let mut builder_runtime: Option<String> = None;

    for (index, assignment) in proposal.assignments.iter().enumerate() {
        let role = normalize_role(&assignment.role).unwrap_or(ManagerRole::GeneralBuilder);

        // Runtime: the CLI's choice if it is ready, otherwise FlagForge AI's.
        let deterministic_runtime = deterministic
            .graph
            .tasks
            .get(index)
            .map(|task| task.routing.selected_runtime_id.clone())
            .or_else(|| capacity.ready_runtime_ids.first().cloned())
            .unwrap_or_default();

        let (runtime_id, runtime_reason) = match assignment
            .runtime_recommendation
            .as_ref()
            .filter(|id| capacity.ready_runtime_ids.contains(id))
        {
            Some(id) => (
                id.clone(),
                if assignment.runtime_reason.trim().is_empty() {
                    "Chosen by the Manager.".to_string()
                } else {
                    assignment.runtime_reason.clone()
                },
            ),
            None => {
                if assignment.runtime_recommendation.is_some() {
                    comparison.runtime_disagreements.push(format!(
                        "“{}” asked for a runtime that is not ready, so FlagForge AI used one that is.",
                        assignment.title
                    ));
                }
                (
                    deterministic_runtime,
                    "FlagForge AI chose a runtime that is ready on this machine.".to_string(),
                )
            }
        };
        if role.writes_files() && builder_runtime.is_none() {
            builder_runtime = Some(runtime_id.clone());
        }

        // Tier: the CLI's, unless deterministic policy says the work is
        // sensitive — in which case sensitive wins, always.
        let cli_tier = normalize_tier(assignment.model_tier_recommendation.as_deref());
        let sensitive =
            classification.touches_sensitive_area || matches!(role, ManagerRole::SecurityReviewer);
        let tier = match (cli_tier, sensitive) {
            (_, true) => {
                if cli_tier.is_some_and(|tier| tier != ModelTier::Advanced) {
                    comparison.model_tier_disagreements.push(format!(
                        "“{}” touches a sensitive area, so FlagForge AI raised it to the strongest tier.",
                        assignment.title
                    ));
                }
                ModelTier::Advanced
            }
            (Some(tier), false) => tier,
            (None, false) => deterministic
                .graph
                .tasks
                .get(index)
                .map(|task| task.model.selected_model_tier)
                .unwrap_or(ModelTier::Balanced),
        };

        let recommended = model_for_tier(&runtime_id, tier);
        let reasoning = normalize_reasoning(assignment.reasoning_level_recommendation.as_deref())
            .filter(|_| {
                recommended
                    .as_ref()
                    .is_some_and(|entry| entry.supports_reasoning_level)
            })
            .or_else(|| {
                recommended
                    .as_ref()
                    .filter(|entry| entry.supports_reasoning_level)
                    .map(|_| match tier {
                        ModelTier::Economy => crate::models::ReasoningLevel::Low,
                        ModelTier::Balanced => crate::models::ReasoningLevel::Medium,
                        ModelTier::Advanced => crate::models::ReasoningLevel::High,
                    })
            });

        // A pane whose runtime matches, else any free pane.
        let terminal = assignable
            .iter()
            .find(|terminal| {
                terminal.runtime_id.as_deref() == Some(runtime_id.as_str())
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

        // The prompt is the CLI's, completed rather than replaced when it falls
        // short of the bar the deterministic Manager already enforces.
        let mut prompt = assignment.generated_prompt.clone();
        let mut quality = check_prompt(&prompt);
        let mut task = ManagerTask {
            id: assignment.id.clone(),
            manager_request_id: request.id.clone(),
            title: if assignment.title.trim().is_empty() {
                format!("Assignment {}", index + 1)
            } else {
                assignment.title.clone()
            },
            objective: assignment.objective.clone(),
            role,
            status: if assignment.dependencies.is_empty() {
                ManagerTaskStatus::Ready
            } else {
                ManagerTaskStatus::WaitingForDependency
            },
            priority: index as u32,
            dependencies: assignment.dependencies.clone(),
            can_run_in_parallel: assignment.can_run_in_parallel,
            estimated_complexity: complexity_of(
                assignment.estimated_complexity.as_deref(),
                classification.complexity,
            ),
            estimated_files: assignment.estimated_files,
            relevant_files: assignment.relevant_files.clone(),
            allowed_scope: assignment.allowed_scope.clone(),
            prohibited_scope: {
                let mut prohibited = request.constraints.protected_paths.clone();
                prohibited.extend(assignment.prohibited_scope.clone());
                if !role.writes_files() {
                    prohibited.push("Any file. This assignment is read-only.".to_string());
                }
                prohibited.push("Anything outside the scope listed above.".to_string());
                prohibited
            },
            acceptance_criteria: assignment.acceptance_criteria.clone(),
            expected_deliverables: assignment.expected_deliverables.clone(),
            proof_requirements: assignment.verification_requirements.clone(),
            assigned_terminal_configuration_id: terminal,
            routing: RuntimeRoutingDecision {
                selected_runtime_id: runtime_id.clone(),
                selected_runtime_reason: runtime_reason,
                fallback_runtime_id: assignment.fallback_runtime.clone().or_else(|| {
                    capacity
                        .ready_runtime_ids
                        .iter()
                        .find(|id| **id != runtime_id)
                        .cloned()
                }),
                confidence: proposal.confidence.clamp(0.0, 1.0),
                runtime_capabilities_used: vec![role.label().to_lowercase()],
            },
            model: AgentModelDecision {
                runtime_id: runtime_id.clone(),
                recommended_model_id: recommended
                    .as_ref()
                    .map(|entry| entry.stable_model_id.clone()),
                selected_model_tier: tier,
                selected_reasoning_level: reasoning,
                fallback_model_id: None,
                reasons: if assignment.model_reason.trim().is_empty() {
                    vec!["Recommended by the Manager.".to_string()]
                } else {
                    vec![assignment.model_reason.clone()]
                },
                confidence: proposal.confidence.clamp(0.0, 1.0),
                estimated_context_size: 0,
                upgrade_conditions: vec![
                    "Raise the tier or the effort level before adding another agent.".to_string(),
                ],
                source: "Manager CLI proposal, checked against FlagForge AI's model catalog"
                    .to_string(),
                confirmed_model_id: None,
                confirmed_reasoning_level: None,
                launch_notes: Vec::new(),
            },
            generated_prompt: String::new(),
            prompt_version: 1,
            prompt_quality: quality.clone(),
        };

        if !quality.is_dispatchable() {
            let (repaired, notes) = repair_prompt(&prompt, &task);
            prompt = repaired;
            quality = check_prompt(&prompt);
            for note in notes {
                validation.repairs.push(note);
            }
        }

        // Repair appends the assignment's own criteria and proof requirements,
        // which came from the CLI and were never part of the prompt the first
        // sweep read. Sweep what will actually be sent, not what arrived.
        if let Some(hit) = super::validate::first_unsafe_fragment(&prompt) {
            validation.no_unsafe_instructions = false;
            validation.no_permission_bypass = false;
            validation.no_arbitrary_commands = false;
            validation.valid = false;
            validation.fallback_required = true;
            validation.errors.push(format!(
                "The assembled prompt for “{}” asked for something FlagForge AI will not send: “{hit}”.",
                task.title
            ));
        }

        // A prompt larger than one PTY write cannot be dispatched at all, so it
        // is caught here rather than failing silently at send time.
        if prompt.len() > crate::session::MAX_PROMPT_BYTES {
            validation.prompt_quality_valid = false;
            validation.valid = false;
            validation.fallback_required = true;
            validation.errors.push(format!(
                "The prompt for “{}” is larger than FlagForge AI can send to a terminal.",
                task.title
            ));
        }

        task.generated_prompt = prompt;
        task.prompt_quality = quality;

        for (criterion, _) in task.acceptance_criteria.iter().enumerate() {
            criterion_assignments.push(CriterionAssignment {
                acceptance_criterion_id: format!("{}_c{criterion}", task.id),
                manager_task_id: task.id.clone(),
                responsible_agent_role: role,
                required_evidence_types: task.proof_requirements.clone(),
                verification_agent_task_id: None,
            });
        }

        tasks.push(task);
    }

    // A security review the CLI left out, when the request clearly needs one and
    // there is room. Deterministic policy adds it; nothing removes it.
    //
    // "Sensitive" covers concurrency, architecture and destructive operations
    // too, and none of those is a job for a security reviewer — a race
    // condition wants a stronger model, not a second agent. Only the areas that
    // are genuinely about security earn the extra role.
    let sensitive = classification
        .sensitive_areas
        .iter()
        .any(|area| SECURITY_REVIEW_AREAS.contains(&area.as_str()));
    let has_security = tasks
        .iter()
        .any(|task| task.role == ManagerRole::SecurityReviewer);
    if sensitive && !has_security {
        if let Some(template) = deterministic
            .graph
            .tasks
            .iter()
            .find(|task| task.role == ManagerRole::SecurityReviewer)
        {
            // The same ceiling the validator used, so the two stages cannot
            // disagree about how many agents this workspace can run.
            let room = capacity
                .available_terminals
                .min(capacity.maximum_concurrent);
            let ceiling = request
                .maximum_agents
                .map(|limit| limit.min(room))
                .unwrap_or(room);
            if tasks.len() < ceiling {
                let mut added = template.clone();
                added.id = format!("{}_security", request.id);
                added.manager_request_id = request.id.clone();
                added.priority = tasks.len() as u32;
                // It reviews whatever writes files, so it waits for all of them.
                added.dependencies = tasks
                    .iter()
                    .filter(|task| task.role.writes_files())
                    .map(|task| task.id.clone())
                    .collect();
                added.status = if added.dependencies.is_empty() {
                    ManagerTaskStatus::Ready
                } else {
                    ManagerTaskStatus::WaitingForDependency
                };
                added.assigned_terminal_configuration_id = assignable
                    .iter()
                    .find(|terminal| {
                        !tasks.iter().any(|task| {
                            task.assigned_terminal_configuration_id.as_deref() == Some(&terminal.id)
                        })
                    })
                    .map(|terminal| terminal.id.clone());
                if added.assigned_terminal_configuration_id.is_some() {
                    comparison
                        .missing_safety_roles
                        .push("Security review".to_string());
                    comparison.reconciliation_actions.push(
                        "FlagForge AI added an independent security review, because this request touches a sensitive area and the Manager did not propose one."
                            .to_string(),
                    );
                    tasks.push(added);
                }
            } else {
                comparison.risk_disagreements.push(
                    "This request touches a sensitive area and there is no room for an independent security review."
                        .to_string(),
                );
            }
        }
    }

    // A verifier that is not the agent that did the work.
    let verifier = tasks
        .iter()
        .find(|task| {
            matches!(
                task.role,
                ManagerRole::Reviewer | ManagerRole::SecurityReviewer | ManagerRole::Tester
            )
        })
        .map(|task| task.id.clone());
    for assignment in criterion_assignments.iter_mut() {
        assignment.verification_agent_task_id = verifier
            .clone()
            .filter(|candidate| *candidate != assignment.manager_task_id);
    }

    // Two writers live at once is a decision only a person may make.
    let parallel_writers = tasks
        .iter()
        .filter(|task| task.role.writes_files() && task.can_run_in_parallel)
        .count();
    let mut shared_folder_notes: Vec<String> = Vec::new();
    if !proposal.shared_folder_risk.trim().is_empty() {
        shared_folder_notes.push(proposal.shared_folder_risk.clone());
    }
    if parallel_writers > 1 {
        shared_folder_notes.push(
            "Shared-folder mode is not isolated. FlagForge AI will not claim these agents cannot conflict."
                .to_string(),
        );
    }

    // Every repair the validator made is something the user should read.
    for repair in &validation.repairs {
        if !comparison.reconciliation_actions.contains(repair) {
            comparison.reconciliation_actions.push(repair.clone());
        }
    }
    for scope in tasks
        .iter()
        .filter(|task| !task.can_run_in_parallel && !task.dependencies.is_empty())
        .map(|task| {
            format!(
                "“{}” runs after another agent rather than beside it.",
                task.title
            )
        })
    {
        if !comparison.scope_disagreements.contains(&scope) {
            comparison.scope_disagreements.push(scope);
        }
    }

    // Roles the deterministic planner would not have used at all. Not removed —
    // the CLI may have seen something — but named, so the count can be argued
    // with.
    for task in &tasks {
        let known = deterministic
            .graph
            .tasks
            .iter()
            .any(|other| other.role == task.role);
        if !known {
            comparison
                .unnecessary_roles
                .push(format!("{} ({})", task.role.label(), task.title));
        }
    }

    for task in &tasks {
        let deterministic_waits = deterministic
            .graph
            .tasks
            .iter()
            .find(|other| other.role == task.role)
            .map(|other| !other.dependencies.is_empty());
        if deterministic_waits == Some(true) && task.dependencies.is_empty() {
            comparison.dependency_disagreements.push(format!(
                "FlagForge AI's own planner would have made “{}” wait for the build.",
                task.title
            ));
        }
    }

    ReconciliationOutcome {
        graph: ManagerTaskGraph {
            manager_request_id: request.id.clone(),
            tasks,
            criterion_assignments,
            requires_shared_folder_acknowledgement: parallel_writers > 1
                || proposal.requires_shared_folder_acknowledgement,
            shared_folder_notes,
        },
        comparison,
    }
}
