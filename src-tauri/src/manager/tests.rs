//! The Manager's promises, checked.
//!
//! The one these all serve: the team is the smallest one that is actually
//! useful, and capacity is a ceiling rather than a target.

use super::*;
use crate::classify::classify;
use crate::context::{ProjectContext, RelevantFile};
use crate::git::GitContext;
use crate::limits::ContextLimits;
use crate::runtime::{RuntimeDetection, RuntimeReadiness};
use crate::workspaces::{
    ProductMode, TerminalConfiguration, WorkspaceConcurrencyPolicy, WorkspaceConfiguration,
    WorkspaceLayoutConfiguration,
};

/* --- fixtures --- */

fn file(path: &str) -> RelevantFile {
    RelevantFile {
        relative_path: path.to_string(),
        reasons: vec!["named in the request".to_string()],
        relevance_score: 10,
        language: None,
        size_bytes: 1_000,
        content_preview: None,
        content_truncated: false,
        start_line: 0,
        end_line: 0,
        warnings: Vec::new(),
    }
}

#[test]
fn swarm_approval_accepts_only_the_active_exact_version() {
    assert_eq!(
        swarm_approval_block(
            Some("mgr_current"),
            "mgr_current",
            3,
            ManagerRequestStatus::Proposed,
            "mgr_current",
            3,
            SwarmProposalStatus::Proposed,
        ),
        None
    );
    assert!(swarm_approval_block(
        Some("mgr_current"),
        "mgr_old",
        2,
        ManagerRequestStatus::Proposed,
        "mgr_current",
        3,
        SwarmProposalStatus::Proposed,
    )
    .unwrap()
    .contains("stale"));
}

#[test]
fn swarm_approval_rejects_duplicate_approval() {
    assert!(swarm_approval_block(
        Some("mgr_current"),
        "mgr_current",
        3,
        ManagerRequestStatus::Approved,
        "mgr_current",
        3,
        SwarmProposalStatus::Approved,
    )
    .unwrap()
    .contains("already been decided"));
}

fn context(files: &[&str]) -> ProjectContext {
    ProjectContext {
        project_path: "/projects/intent".to_string(),
        project_name: "intent".to_string(),
        languages: vec!["TypeScript".to_string(), "Rust".to_string()],
        frameworks: vec!["React".to_string()],
        git: GitContext {
            is_repository: true,
            current_branch: Some("main".to_string()),
            ..GitContext::default()
        },
        important_files: Vec::new(),
        limited_file_tree: Vec::new(),
        tree_truncated: false,
        likely_build_commands: vec!["npm run build".to_string()],
        likely_test_commands: vec!["npm test".to_string()],
        relevant_files: files.iter().map(|path| file(path)).collect(),
        context_warnings: Vec::new(),
        total_entries_scanned: 120,
        is_large_project: false,
        relevance_confidence_low: false,
        total_context_chars: 4_000,
        context_limit_reached: false,
        limits: ContextLimits::default(),
    }
}

fn runtime(id: &str, name: &str, ready: bool) -> RuntimeDetection {
    let readiness = if ready {
        RuntimeReadiness::Ready
    } else {
        RuntimeReadiness::InstallationRequired
    };
    RuntimeDetection {
        display_name: name.to_string(),
        ..RuntimeDetection::fixture(id, readiness)
    }
}

fn both_runtimes() -> Vec<RuntimeDetection> {
    vec![
        runtime(RUNTIME_CLAUDE_CODE, "Claude Code", true),
        runtime(RUNTIME_CODEX_CLI, "Codex CLI", true),
    ]
}

fn workspace(terminal_count: usize) -> WorkspaceConfiguration {
    let terminals = (0..terminal_count)
        .map(|index| TerminalConfiguration {
            id: format!("trm_{index}"),
            pane_id: format!("pane_{index}"),
            position: index as u32,
            runtime_id: Some(if index % 2 == 0 {
                RUNTIME_CLAUDE_CODE.to_string()
            } else {
                RUNTIME_CODEX_CLI.to_string()
            }),
            role: None,
            display_name: format!("Terminal {}", index + 1),
            auto_start: false,
            working_dir: None,
            created_at: 1,
        })
        .collect();

    WorkspaceConfiguration {
        id: "wsc_1".to_string(),
        project_id: "prj_1".to_string(),
        name: "intent".to_string(),
        created_at: 1,
        updated_at: 1,
        last_opened_at: 1,
        product_mode: ProductMode::ProofSpace,
        layout: WorkspaceLayoutConfiguration {
            preset_id: "custom".to_string(),
            rows: 2,
            columns: 4,
            terminal_count: terminal_count as u32,
            custom: true,
            pane_sizes: Vec::new(),
        },
        terminals,
        setup_version: 2,
        concurrency: WorkspaceConcurrencyPolicy {
            maximum_concurrent_sessions: 8,
            auto_start_assigned_terminals: false,
            startup_mode: crate::workspaces::StartupMode::Parallel,
            startup_delay_ms: 200,
            stop_all_on_workspace_close: false,
            isolation_mode: crate::workspaces::IsolationMode::SharedProjectFolder,
        },
    }
}

fn request(text: &str) -> ManagerRequest {
    ManagerRequest {
        id: "mgr_1".to_string(),
        workspace_configuration_id: "wsc_1".to_string(),
        project_id: "prj_1".to_string(),
        user_request: text.to_string(),
        created_at: 1,
        updated_at: 1,
        status: ManagerRequestStatus::Draft,
        constraints: ManagerConstraints::default(),
        maximum_agents: None,
        user_budget_preference: BudgetPreference::Balanced,
        shared_folder_acknowledged: false,
        approved_at: None,
    }
}

/// Runs the whole pipeline the way `lib.rs` does.
fn propose_for(
    text: &str,
    files: &[&str],
    terminal_count: usize,
    tweak: impl FnOnce(&mut ManagerRequest),
) -> ManagerProposal {
    propose_for_mode(text, files, terminal_count, ProductMode::ProofSpace, tweak)
}

fn propose_for_mode(
    text: &str,
    files: &[&str],
    terminal_count: usize,
    mode: ProductMode,
    tweak: impl FnOnce(&mut ManagerRequest),
) -> ManagerProposal {
    let mut req = request(text);
    tweak(&mut req);
    let ctx = context(files);
    let classification = classify(&req.user_request, &ctx);
    let mut configuration = workspace(terminal_count);
    configuration.product_mode = mode;
    let capacity = capacity_for(&configuration, &both_runtimes(), &[]);
    let refinement = crate::refine::refine(
        &req.user_request,
        &classification,
        &ctx,
        &req.constraints.protected_paths,
        "cnv_test",
        &req.id,
        &[],
    );
    propose(
        &req,
        &classification,
        &refinement,
        &ctx,
        &configuration,
        &capacity,
        &RoutingPolicy::default(),
        20_000,
    )
}

fn roles(proposal: &ManagerProposal) -> Vec<ManagerRole> {
    proposal.graph.tasks.iter().map(|task| task.role).collect()
}

/* --- team sizing --- */

#[test]
fn a_small_bug_gets_one_agent_however_many_terminals_are_free() {
    // Eight ready terminals, and the request still only justifies one agent.
    let proposal = propose_for(
        "Fix the padding on the Settings button.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    assert_eq!(proposal.team.recommended_agent_count, 1);
    assert_eq!(roles(&proposal), vec![ManagerRole::GeneralBuilder]);
    assert_eq!(proposal.team.available_terminal_count, 8);
    // And it says why the others were not used.
    assert!(proposal
        .team
        .rejected_extra_agents
        .iter()
        .any(|entry| entry.role == ManagerRole::Reviewer));
    assert!(proposal
        .team
        .rejected_extra_agents
        .iter()
        .all(|entry| !entry.reason.trim().is_empty()));
}

#[test]
fn a_hard_one_file_bug_gets_a_stronger_model_rather_than_more_agents() {
    // Sensitive and hard, but named at one file: one agent, strongest tier.
    let proposal = propose_for(
        "Fix the race condition in the authentication token refresh in auth.rs.",
        &["src-tauri/src/auth.rs"],
        8,
        |_| {},
    );

    let builders = proposal
        .graph
        .tasks
        .iter()
        .filter(|task| task.role.writes_files())
        .count();
    assert_eq!(builders, 1, "one builder, not a crowd");

    let builder = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .expect("a builder exists");
    assert_eq!(builder.model.selected_model_tier, ModelTier::Advanced);
    assert_eq!(
        builder.model.selected_reasoning_level,
        Some(ReasoningLevel::High)
    );
}

#[test]
fn a_medium_feature_gets_only_the_roles_that_earn_a_place() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx", "src/lib/storage.ts"],
        8,
        |_| {},
    );

    let selected = roles(&proposal);
    assert!(
        (2..=3).contains(&selected.len()),
        "a medium feature should be 2-3 agents, got {selected:?}"
    );
    assert!(selected.iter().any(|role| role.writes_files()));
    assert!(selected.contains(&ManagerRole::Reviewer));
    // No filler: every task has a real objective.
    for task in &proposal.graph.tasks {
        assert!(task.objective.len() > 12, "{} is a filler task", task.title);
    }
}

#[test]
fn a_broad_cross_system_request_separates_real_workstreams() {
    let proposal = propose_for(
        "Add authentication, a settings dashboard page, database migration and persistence, tests, and a security review.",
        &[
            "src/pages/Settings.tsx",
            "src/components/Auth.tsx",
            "src-tauri/src/auth.rs",
            "src-tauri/src/store.rs",
        ],
        8,
        |_| {},
    );

    let selected = roles(&proposal);
    assert!(
        selected.len() >= 4,
        "expected a real team, got {selected:?}"
    );
    assert!(selected.contains(&ManagerRole::FrontendBuilder));
    assert!(selected.contains(&ManagerRole::BackendBuilder));
    assert!(selected.contains(&ManagerRole::Tester));
    assert!(selected.contains(&ManagerRole::SecurityReviewer));

    // Security work always gets the strongest tier.
    let security = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role == ManagerRole::SecurityReviewer)
        .expect("a security reviewer");
    assert_eq!(security.model.selected_model_tier, ModelTier::Advanced);
}

#[test]
fn the_team_never_exceeds_what_the_workspace_can_run() {
    // A broad request in a workspace whose concurrency policy allows two
    // sessions at once. Panes are no longer the cap — approval creates the ones
    // a plan is short of — but the policy still is.
    let request = request(
        "Add authentication, a settings dashboard page, database migration and persistence, tests, and a security review.",
    );
    let context = context(&["src/pages/Settings.tsx", "src-tauri/src/auth.rs"]);
    let classification = classify(&request.user_request, &context);
    let mut configuration = workspace(2);
    configuration.concurrency.maximum_concurrent_sessions = 2;
    let capacity = capacity_for(&configuration, &both_runtimes(), &[]);
    let refinement = crate::refine::refine(
        &request.user_request,
        &classification,
        &context,
        &[],
        "cnv_test",
        &request.id,
        &[],
    );
    let proposal = propose(
        &request,
        &classification,
        &refinement,
        &context,
        &configuration,
        &capacity,
        &RoutingPolicy::default(),
        20_000,
    );

    assert_eq!(capacity.usable_terminals(), 2);
    assert!(proposal.team.recommended_agent_count <= 2);
    assert_eq!(
        proposal.graph.tasks.len(),
        proposal.team.recommended_agent_count
    );
    assert!(!proposal.team.rejected_extra_agents.is_empty());
    // A build always survives the cut.
    assert!(proposal
        .graph
        .tasks
        .iter()
        .any(|task| task.role.writes_files()));
}

#[test]
fn panes_that_do_not_exist_yet_no_longer_cap_the_team() {
    // The bug this covers: a workspace with two panes could never run a
    // four-agent plan, even though approval creates the panes it needs.
    let proposal = propose_for(
        "Add authentication, a settings dashboard page, database migration and persistence, tests, and a security review.",
        &["src/pages/Settings.tsx", "src-tauri/src/auth.rs"],
        2,
        |_| {},
    );
    assert!(
        proposal.graph.tasks.len() > 2,
        "two existing panes still capped the plan: {:?}",
        roles(&proposal)
    );
}

#[test]
fn a_user_agent_limit_is_obeyed_and_explained() {
    let proposal = propose_for(
        "Add authentication, a settings dashboard, database persistence, tests, and security review.",
        &["src/pages/Settings.tsx", "src-tauri/src/auth.rs"],
        8,
        |request| request.maximum_agents = Some(1),
    );

    assert_eq!(proposal.team.recommended_agent_count, 1);
    assert!(proposal
        .team
        .rejected_extra_agents
        .iter()
        .any(|entry| entry.reason.contains("agent limit")));
}

#[test]
fn asking_for_review_and_tests_adds_them_and_refusing_removes_them() {
    let with = propose_for(
        "Rename a label in the header.",
        &["src/App.tsx"],
        8,
        |req| {
            req.constraints.require_independent_review = Some(true);
            req.constraints.require_tests = Some(true);
        },
    );
    assert!(roles(&with).contains(&ManagerRole::Reviewer));
    assert!(roles(&with).contains(&ManagerRole::Tester));

    let without = propose_for(
        "Add a settings page with a theme toggle that stays saved.",
        &["src/pages/Settings.tsx"],
        8,
        |req| {
            req.constraints.require_independent_review = Some(false);
            req.constraints.require_tests = Some(false);
        },
    );
    assert!(!roles(&without).contains(&ManagerRole::Reviewer));
    assert!(!roles(&without).contains(&ManagerRole::Tester));
}

/* --- task graph --- */

#[test]
fn dependent_work_waits_and_independent_work_does_not() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    let builder = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .expect("a builder");
    assert!(builder.dependencies.is_empty());
    assert_eq!(builder.status, ManagerTaskStatus::Ready);

    let reviewer = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role == ManagerRole::Reviewer)
        .expect("a reviewer");
    assert_eq!(reviewer.dependencies, vec![builder.id.clone()]);
    assert_eq!(reviewer.status, ManagerTaskStatus::WaitingForDependency);

    // Only the builder may be sent anything yet.
    let ready = ready_task_ids(&proposal.graph, nothing_satisfied());
    assert_eq!(ready, vec![builder.id.clone()]);
}

#[test]
fn a_process_that_merely_ended_never_unblocks_its_dependent() {
    let mut proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let builder_id = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .map(|task| task.id.clone())
        .expect("a builder");

    for task in &mut proposal.graph.tasks {
        if task.id == builder_id {
            task.status = ManagerTaskStatus::Ended;
        }
    }

    // Its session ended and nothing checked it, so nothing behind it moves.
    let ready = ready_task_ids(&proposal.graph, nothing_satisfied());
    let dependents: Vec<&ManagerTask> = proposal
        .graph
        .tasks
        .iter()
        .filter(|task| task.dependencies.contains(&builder_id))
        .collect();
    assert!(!dependents.is_empty(), "this plan has a dependent to hold");
    for dependent in dependents {
        assert!(
            !ready.contains(&dependent.id),
            "“{}” started on a process exit alone",
            dependent.title
        );
    }
}

#[test]
fn a_verified_dependency_unblocks_its_dependent() {
    let mut proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let builder_id = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .map(|task| task.id.clone())
        .expect("a builder");
    for task in &mut proposal.graph.tasks {
        if task.id == builder_id {
            task.status = ManagerTaskStatus::Completed;
        }
    }

    let satisfied = BTreeSet::from([builder_id.clone()]);
    let ready = ready_task_ids(&proposal.graph, &satisfied);
    assert!(ready.iter().any(|id| *id != builder_id));
    assert!(!ready.contains(&builder_id));

    // And the newly released ones are recorded as released, not inferred.
    let unblocked = refresh_statuses(&mut proposal.graph, &satisfied);
    assert!(!unblocked.is_empty());
}

#[test]
fn the_dependency_policy_needs_a_report_and_a_finished_check() {
    // A process exit is worth nothing on its own.
    assert!(!dependency_satisfied(
        ManagerTaskStatus::Ended,
        false,
        false,
        false
    ));
    // A report with no check is still not enough.
    assert!(!dependency_satisfied(
        ManagerTaskStatus::Ended,
        true,
        false,
        false
    ));
    // Reported and checked — whatever the check said — releases the dependent.
    assert!(dependency_satisfied(
        ManagerTaskStatus::Ended,
        true,
        true,
        false
    ));
    // A person may always decide to move on.
    assert!(dependency_satisfied(
        ManagerTaskStatus::Ended,
        false,
        false,
        true
    ));
    // Verified is verified.
    assert!(dependency_satisfied(
        ManagerTaskStatus::Completed,
        false,
        false,
        false
    ));
    // Nothing still running releases anything.
    for status in [
        ManagerTaskStatus::Running,
        ManagerTaskStatus::Dispatched,
        ManagerTaskStatus::Failed,
        ManagerTaskStatus::Blocked,
    ] {
        assert!(!dependency_satisfied(status, true, true, true));
    }
}

#[test]
fn a_failed_prerequisite_blocks_everything_behind_it() {
    let mut proposal = propose_for(
        "Add authentication, a settings dashboard, database persistence, tests, and security review.",
        &["src/pages/Settings.tsx", "src-tauri/src/auth.rs"],
        8,
        |_| {},
    );
    let first = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .map(|task| task.id.clone())
        .expect("a builder");
    for task in &mut proposal.graph.tasks {
        if task.id == first {
            task.status = ManagerTaskStatus::Failed;
        }
    }

    let blocked = blocked_by_failure(&proposal.graph);
    assert!(
        !blocked.is_empty(),
        "a failed build must block its dependents"
    );
    assert!(!blocked.contains(&first));
    // And nothing downstream is offered for dispatch.
    for id in &blocked {
        assert!(!ready_task_ids(&proposal.graph, nothing_satisfied()).contains(id));
    }
}

#[test]
fn a_dependency_loop_is_found_before_anything_is_approved() {
    let mut proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    assert_eq!(find_cycle(&proposal.graph.tasks), None);
    assert!(validate_graph(&proposal.graph).is_empty());

    // Point the first task back at the last one.
    let last = proposal.graph.tasks.last().expect("a task").id.clone();
    proposal.graph.tasks[0].dependencies.push(last);

    let cycle = find_cycle(&proposal.graph.tasks).expect("the loop is found");
    assert!(cycle.len() >= 2);
    assert!(validate_graph(&proposal.graph)
        .iter()
        .any(|problem| problem.contains("loop")));
}

#[test]
fn a_dependency_on_a_removed_agent_is_reported() {
    let mut proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    // The user removed the builder but kept the reviewer.
    proposal
        .graph
        .tasks
        .retain(|task| !task.role.writes_files());

    assert!(validate_graph(&proposal.graph)
        .iter()
        .any(|problem| problem.contains("no longer in the plan")));
}

#[test]
fn proofswarm_validates_the_plan_without_requiring_future_terminals() {
    let mut proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    for task in &mut proposal.graph.tasks {
        task.assigned_terminal_configuration_id = None;
    }

    assert!(validate_graph(&proposal.graph)
        .iter()
        .any(|problem| problem.contains("no terminal")));
    assert!(validate_swarm_graph(&proposal.graph).is_empty());

    let last = proposal.graph.tasks.last().expect("a task").id.clone();
    proposal.graph.tasks[0].dependencies.push(last);
    assert!(validate_swarm_graph(&proposal.graph)
        .iter()
        .any(|problem| problem.contains("loop")));
}

/* --- shared folder safety --- */

#[test]
fn writable_agents_with_overlapping_scopes_are_serialised() {
    let mut tasks = vec![
        stub_task(
            "a",
            ManagerRole::GeneralBuilder,
            vec!["src/pages/Settings.tsx".into()],
        ),
        stub_task(
            "b",
            ManagerRole::IntegrationAgent,
            vec!["src/pages/Settings.tsx".into()],
        ),
    ];
    let (acknowledge, notes) = apply_shared_folder_safety(&mut tasks);

    assert_eq!(tasks[1].dependencies, vec!["a".to_string()]);
    assert!(!tasks[1].can_run_in_parallel);
    assert_eq!(tasks[1].status, ManagerTaskStatus::WaitingForDependency);
    // One writer at a time, so nothing to acknowledge.
    assert!(!acknowledge);
    assert!(notes.iter().any(|note| note.contains("overlap")));
}

#[test]
fn independent_scopes_may_run_together_but_must_be_acknowledged() {
    let mut tasks = vec![
        stub_task(
            "a",
            ManagerRole::FrontendBuilder,
            vec!["src/pages/Settings.tsx".into()],
        ),
        stub_task(
            "b",
            ManagerRole::BackendBuilder,
            vec!["src-tauri/src/store.rs".into()],
        ),
    ];
    let (acknowledge, notes) = apply_shared_folder_safety(&mut tasks);

    assert!(tasks[1].dependencies.is_empty());
    assert!(
        acknowledge,
        "two live writers need a person to accept the risk"
    );
    assert!(notes.iter().any(|note| note.contains("not isolated")));
}

#[test]
fn a_scope_that_names_no_path_is_treated_as_the_whole_project() {
    // The safe reading: an unbounded scope overlaps everything.
    assert!(scopes_overlap(
        &["The user interface layer of this project".to_string()],
        &["src-tauri/src/store.rs".to_string()]
    ));
    assert!(!scopes_overlap(
        &["src/pages/Settings.tsx".to_string()],
        &["src-tauri/src/store.rs".to_string()]
    ));
    assert!(scopes_overlap(
        &["src/pages".to_string()],
        &["src/pages/Settings.tsx".to_string()]
    ));
}

fn stub_task(id: &str, role: ManagerRole, allowed_scope: Vec<String>) -> ManagerTask {
    ManagerTask {
        id: id.to_string(),
        manager_request_id: "mgr_1".to_string(),
        title: format!("Task {id}"),
        objective: "Do the thing that was asked.".to_string(),
        role,
        status: ManagerTaskStatus::Ready,
        priority: 0,
        dependencies: Vec::new(),
        can_run_in_parallel: true,
        estimated_complexity: TaskComplexity::Medium,
        estimated_files: 2,
        relevant_files: Vec::new(),
        allowed_scope,
        prohibited_scope: vec!["Everything else".to_string()],
        acceptance_criteria: vec!["It works.".to_string()],
        expected_deliverables: vec!["The change.".to_string()],
        proof_requirements: vec!["Build result".to_string()],
        assigned_terminal_configuration_id: Some("trm_0".to_string()),
        routing: RuntimeRoutingDecision {
            selected_runtime_id: RUNTIME_CLAUDE_CODE.to_string(),
            selected_runtime_reason: "test".to_string(),
            fallback_runtime_id: None,
            confidence: 1.0,
            runtime_capabilities_used: Vec::new(),
        },
        model: AgentModelDecision {
            runtime_id: RUNTIME_CLAUDE_CODE.to_string(),
            recommended_model_id: Some("sonnet".to_string()),
            selected_model_tier: ModelTier::Balanced,
            selected_reasoning_level: Some(ReasoningLevel::Medium),
            fallback_model_id: None,
            reasons: Vec::new(),
            confidence: 1.0,
            estimated_context_size: 1_000,
            upgrade_conditions: Vec::new(),
            source: "test".to_string(),
            confirmed_model_id: None,
            confirmed_reasoning_level: None,
            launch_notes: Vec::new(),
        },
        generated_prompt: String::new(),
        prompt_version: 1,
        prompt_quality: check_prompt(""),
    }
}

/* --- prompts --- */

#[test]
fn every_generated_prompt_carries_what_the_agent_needs_and_nothing_else() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx", "src/lib/storage.ts"],
        8,
        |_| {},
    );

    for task in &proposal.graph.tasks {
        let prompt = &task.generated_prompt;
        for (section, _) in REQUIRED_SECTIONS {
            assert!(prompt.contains(section), "{} lacks {section}", task.title);
        }
        assert!(prompt.contains("intent"), "the project is not named");
        assert!(prompt.contains("/projects/intent"), "no working directory");
        assert!(prompt.contains(task.role.label()), "the role is not stated");
        assert!(
            prompt.contains("Do not claim this assignment succeeded unless you verified it"),
            "no instruction against claiming unverified success"
        );
        assert!(task.prompt_quality.is_dispatchable());
        // One task's prompt, not a dump of the project.
        assert!(prompt.len() < 8_000);
    }
}

#[test]
fn structured_reporting_contract_is_proofswarm_only() {
    let text = "Fix the padding on the Settings button.";
    let files = ["src/pages/Settings.tsx"];
    let proofspace = propose_for_mode(text, &files, 2, ProductMode::ProofSpace, |_| {});
    let proofswarm = propose_for_mode(text, &files, 2, ProductMode::ProofSwarm, |_| {});

    assert!(!proofspace.graph.tasks[0]
        .generated_prompt
        .contains("PROOFSWARM REPORTING CONTRACT"));
    assert!(proofswarm.graph.tasks[0]
        .generated_prompt
        .contains("PROOFSWARM REPORTING CONTRACT"));
    assert!(proofswarm.graph.tasks[0]
        .generated_prompt
        .contains("<<<PROOFSWARM_REPORT>>>"));
}

#[test]
fn prompts_are_role_specific_rather_than_one_prompt_for_everyone() {
    let proposal = propose_for(
        "Add authentication, a settings dashboard, database persistence, tests, and security review.",
        &["src/pages/Settings.tsx", "src-tauri/src/auth.rs"],
        8,
        |_| {},
    );

    let prompt_for = |role: ManagerRole| {
        proposal
            .graph
            .tasks
            .iter()
            .find(|task| task.role == role)
            .map(|task| task.generated_prompt.clone())
    };

    if let Some(tester) = prompt_for(ManagerRole::Tester) {
        assert!(tester.contains("Do not implement the feature"));
        assert!(tester.contains("read-only"));
    }
    if let Some(security) = prompt_for(ManagerRole::SecurityReviewer) {
        assert!(security.contains("authorisation"));
        assert!(security.contains("read-only"));
    }

    // No two agents are sent the same text.
    let prompts: Vec<&String> = proposal
        .graph
        .tasks
        .iter()
        .map(|task| &task.generated_prompt)
        .collect();
    for (index, prompt) in prompts.iter().enumerate() {
        for other in &prompts[index + 1..] {
            assert_ne!(prompt, other, "two agents got the same prompt");
        }
    }
}

#[test]
fn a_read_only_role_is_told_it_may_change_nothing() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let reviewer = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role == ManagerRole::Reviewer)
        .expect("a reviewer");

    assert!(!reviewer.role.writes_files());
    assert!(reviewer
        .prohibited_scope
        .iter()
        .any(|entry| entry.contains("read-only")));
}

#[test]
fn protected_paths_reach_every_prompt() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |request| {
            request.constraints.protected_paths = vec!["src-tauri/src/session.rs".to_string()];
        },
    );

    for task in &proposal.graph.tasks {
        assert!(
            task.generated_prompt.contains("src-tauri/src/session.rs"),
            "{} was not told what is protected",
            task.title
        );
    }
}

#[test]
fn a_weak_prompt_is_caught_and_repaired_rather_than_sent() {
    let weak = "ROLE\nYou are the Builder.\n\nOBJECTIVE\nMake it better.";
    let quality = check_prompt(weak);

    assert!(!quality.is_dispatchable());
    assert!(!quality.has_acceptance_criteria);
    assert!(!quality.has_verification_instructions);
    assert!(quality.score < MINIMUM_PROMPT_SCORE);
    assert!(!quality.warnings.is_empty());

    let task = stub_task("a", ManagerRole::GeneralBuilder, vec!["src/a.ts".into()]);
    let (repaired, notes) = repair_prompt(weak, &task);

    assert!(repaired.contains("ACCEPTANCE CRITERIA"));
    assert!(repaired.contains("VERIFICATION"));
    assert!(repaired.contains("DELIVERABLE"));
    assert!(
        repaired.starts_with(weak),
        "the user's wording was rewritten"
    );
    assert!(notes
        .iter()
        .any(|note| note.contains("measurable verification")));
    // The explanation is a sentence, not a transcript of how it was decided.
    for note in &notes {
        assert!(note.len() < 160);
    }
}

#[test]
fn contradictory_instructions_fail_the_check() {
    let conflicted = format!(
        "{}\n\nDo not change any files. Now implement the change.",
        "ROLE\nx\n\nOBJECTIVE\nAn objective long enough to pass.\n\nYOUR SCOPE\nx\n\nDO NOT CHANGE\nx\n\nACCEPTANCE CRITERIA\nx\n\nVERIFICATION\nx\n\nDELIVERABLE\nx"
    );
    let quality = check_prompt(&conflicted);
    assert!(!quality.avoids_conflicting_instructions);
    assert!(quality
        .warnings
        .iter()
        .any(|warning| warning.contains("forbids and requires")));
}

/* --- routing --- */

#[test]
fn review_is_put_on_a_different_runtime_from_the_build() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    let builder = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .expect("a builder");
    let reviewer = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role == ManagerRole::Reviewer)
        .expect("a reviewer");

    assert_ne!(
        builder.routing.selected_runtime_id, reviewer.routing.selected_runtime_id,
        "an independent review should not be the same runtime again"
    );
}

#[test]
fn an_unavailable_runtime_is_never_assigned() {
    let ctx = context(&["src/pages/Settings.tsx"]);
    let req = request("Add a settings page with a theme toggle that stays saved.");
    let classification = classify(&req.user_request, &ctx);
    let configuration = workspace(4);
    // Only Claude Code is ready.
    let runtimes = vec![
        runtime(RUNTIME_CLAUDE_CODE, "Claude Code", true),
        runtime(RUNTIME_CODEX_CLI, "Codex CLI", false),
    ];
    let capacity = capacity_for(&configuration, &runtimes, &[]);
    let refinement = crate::refine::refine(
        &req.user_request,
        &classification,
        &ctx,
        &[],
        "cnv_test",
        &req.id,
        &[],
    );
    let proposal = propose(
        &req,
        &classification,
        &refinement,
        &ctx,
        &configuration,
        &capacity,
        &RoutingPolicy::default(),
        20_000,
    );

    for task in &proposal.graph.tasks {
        assert_eq!(task.routing.selected_runtime_id, RUNTIME_CLAUDE_CODE);
        // The pane it was given really runs that runtime.
        let terminal = task
            .assigned_terminal_configuration_id
            .as_ref()
            .expect("a terminal");
        let pane = configuration
            .terminals
            .iter()
            .find(|entry| entry.id == *terminal)
            .expect("a real pane");
        assert_eq!(pane.runtime_id.as_deref(), Some(RUNTIME_CLAUDE_CODE));
    }
    // Only the panes with a ready runtime were counted as capacity.
    assert_eq!(capacity.available_terminals, 2);
}

#[test]
fn a_user_runtime_preference_wins_when_it_is_ready() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |request| {
            request.constraints.preferred_runtime_ids = vec![RUNTIME_CODEX_CLI.to_string()];
        },
    );

    for task in &proposal.graph.tasks {
        assert_eq!(task.routing.selected_runtime_id, RUNTIME_CODEX_CLI);
    }
}

#[test]
fn no_assignment_ever_claims_a_model_that_was_not_launched() {
    let proposal = propose_for(
        "Add authentication, a settings dashboard, database persistence, tests, and security review.",
        &["src/pages/Settings.tsx", "src-tauri/src/auth.rs"],
        8,
        |_| {},
    );

    for task in &proposal.graph.tasks {
        assert_eq!(
            task.model.confirmed_model_id, None,
            "nothing has launched yet"
        );
        assert_eq!(task.model.confirmed_reasoning_level, None);
        assert_eq!(task.model.source, "FlagForge AI local model catalog");
        // Codex now documents model names, so FlagForge AI recommends one — but
        // only ever one of its own catalog entries, and still as a
        // recommendation: the CLI validates account access at session start,
        // so nothing is claimed as confirmed before a launch.
        if task.routing.selected_runtime_id == RUNTIME_CODEX_CLI {
            let codex_ids: Vec<String> = crate::models::catalog()
                .into_iter()
                .filter(|entry| entry.runtime_id == RUNTIME_CODEX_CLI && entry.supported)
                .map(|entry| entry.stable_model_id)
                .collect();
            let recommended = task.model.recommended_model_id.as_deref();
            assert!(
                recommended.is_some_and(|id| codex_ids.iter().any(|candidate| candidate == id)),
                "a Codex recommendation must come from the Codex catalog, got {recommended:?}"
            );
        }
    }
}

#[test]
fn keeping_usage_down_lowers_the_tier_but_never_for_security() {
    let thrifty = propose_for(
        "Refactor the whole codebase architecture across every module.",
        &["src/App.tsx"],
        8,
        |request| request.user_budget_preference = BudgetPreference::Economical,
    );
    let builder = thrifty
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .expect("a builder");
    assert_eq!(builder.model.selected_model_tier, ModelTier::Balanced);

    let sensitive = propose_for(
        "Rework the authentication and payment flow across every module.",
        &["src-tauri/src/auth.rs"],
        8,
        |request| request.user_budget_preference = BudgetPreference::Economical,
    );
    for task in &sensitive.graph.tasks {
        assert_eq!(
            task.model.selected_model_tier,
            ModelTier::Advanced,
            "{} was downgraded on sensitive work",
            task.title
        );
    }
}

/* --- proof contract --- */

#[test]
fn every_acceptance_criterion_names_who_owns_it_and_what_would_prove_it() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    assert!(!proposal.graph.criterion_assignments.is_empty());
    for assignment in &proposal.graph.criterion_assignments {
        assert!(!assignment.required_evidence_types.is_empty());
        assert!(proposal
            .graph
            .tasks
            .iter()
            .any(|task| task.id == assignment.manager_task_id));
        // A verifier is never the agent that did the work.
        if let Some(verifier) = &assignment.verification_agent_task_id {
            assert_ne!(*verifier, assignment.manager_task_id);
        }
    }

    // Nothing claims the evidence exists yet.
    for task in &proposal.graph.tasks {
        assert_ne!(task.status, ManagerTaskStatus::Completed);
    }
}

#[test]
fn a_proposal_starts_nothing_and_says_what_it_would_cost() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    assert_eq!(proposal.request.status, ManagerRequestStatus::Proposed);
    assert_eq!(proposal.request.approved_at, None);
    assert!(!proposal.request.shared_folder_acknowledged);
    for task in &proposal.graph.tasks {
        assert!(matches!(
            task.status,
            ManagerTaskStatus::Ready | ManagerTaskStatus::WaitingForDependency
        ));
    }
    assert!(proposal
        .risks
        .iter()
        .any(|risk| risk.contains("account limits")));
}

/* --- records --- */

#[test]
fn a_workspace_written_before_the_manager_existed_still_loads() {
    // Exactly what version 4 wrote: no manager tables at all.
    let older = serde_json::json!({
        "version": 4,
        "importedLegacyTaskState": true,
        "importedLegacyProjects": true,
        "projects": [],
        "tasks": [],
        "plans": [],
        "agentRuns": [],
        "agentEvents": [],
        "evidence": [],
        "reviewResults": [],
        "workspaceConfigurations": []
    });

    let workspace: crate::records::Workspace =
        serde_json::from_value(older).expect("an older workspace still parses");
    assert!(workspace.manager_requests.is_empty());
    assert!(workspace.manager_task_graphs.is_empty());
    assert!(workspace.manager_dispatches.is_empty());
    assert!(workspace.manager_events.is_empty());
}

#[test]
fn nothing_the_manager_stores_can_hold_reasoning_or_terminal_output() {
    // Serialised shapes are checked by key, so a field added later that could
    // carry a scratchpad fails here rather than shipping.
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    let event = event(
        &proposal.request.id,
        None,
        ManagerEventType::PromptDispatched,
        "Assignment sent to its terminal.",
        0,
    );
    let json = serde_json::to_string(&event).expect("an event serialises");
    for banned in [
        "reasoning",
        "thinking",
        "scratch",
        "chainOfThought",
        "output",
    ] {
        assert!(
            !json.contains(banned),
            "an event carried a `{banned}` field"
        );
    }

    // The prompt is stored, because it is what the user approved. Nothing else
    // about what an agent did is.
    let task = serde_json::to_string(&proposal.graph.tasks[0]).expect("a task serialises");
    for banned in [
        "terminalOutput",
        "transcript",
        "reasoning",
        "chainOfThought",
    ] {
        assert!(!task.contains(banned), "a task carried a `{banned}` field");
    }
}

/* --- dispatch --- */

/// Nothing counts as satisfied unless a test says so, which is the safe default.
fn nothing_satisfied() -> &'static BTreeSet<String> {
    static EMPTY: std::sync::OnceLock<BTreeSet<String>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(BTreeSet::new)
}

fn dispatch_for<'a>(
    request: &'a ManagerRequest,
    graph: &'a ManagerTaskGraph,
    task_id: &'a str,
    sent: &'a [u32],
) -> DispatchContext<'a> {
    dispatch_for_satisfied(request, graph, task_id, sent, nothing_satisfied())
}

fn dispatch_for_satisfied<'a>(
    request: &'a ManagerRequest,
    graph: &'a ManagerTaskGraph,
    task_id: &'a str,
    sent: &'a [u32],
    satisfied: &'a BTreeSet<String>,
) -> DispatchContext<'a> {
    DispatchContext {
        request,
        graph,
        task_id,
        blocking_questions_open: false,
        session_workspace_id: Some("wsc_1"),
        session_terminal_id: graph
            .tasks
            .iter()
            .find(|task| task.id == task_id)
            .and_then(|task| task.assigned_terminal_configuration_id.as_deref()),
        session_is_running: true,
        cli_settled: true,
        cli_awaiting_user: false,
        user_confirmed_ready: false,
        already_dispatched_versions: sent,
        satisfied_dependencies: satisfied,
    }
}

#[test]
fn nothing_is_sent_before_the_plan_is_approved() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let id = proposal.graph.tasks[0].id.clone();

    // Proposed is not approved.
    let blocked = dispatch_block(&dispatch_for(&proposal.request, &proposal.graph, &id, &[]));
    assert_eq!(
        blocked.as_deref(),
        Some("This plan has not been approved yet.")
    );

    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    assert_eq!(
        dispatch_block(&dispatch_for(&approved, &proposal.graph, &id, &[])),
        None
    );
}

#[test]
fn a_prompt_is_sent_once_per_version_and_can_be_resent_after_an_edit() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let id = proposal.graph.tasks[0].id.clone();

    // A re-render must not send the same text twice.
    assert_eq!(
        dispatch_block(&dispatch_for(&approved, &proposal.graph, &id, &[1])).as_deref(),
        Some("This assignment has already been sent.")
    );

    // Editing the prompt bumps the version, so the new text may go.
    let mut edited = proposal.graph.clone();
    edited.tasks[0].prompt_version = 2;
    assert_eq!(
        dispatch_block(&dispatch_for(&approved, &edited, &id, &[1])),
        None
    );
}

#[test]
fn a_prompt_never_crosses_a_terminal_or_a_workspace() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let id = proposal.graph.tasks[0].id.clone();

    // A session in someone else's pane.
    let mut wrong_terminal = dispatch_for(&approved, &proposal.graph, &id, &[]);
    wrong_terminal.session_terminal_id = Some("trm_someone_else");
    assert_eq!(
        dispatch_block(&wrong_terminal).as_deref(),
        Some("No session is running in that assignment's terminal.")
    );

    // The right pane id, but a session belonging to another workspace.
    let mut wrong_workspace = dispatch_for(&approved, &proposal.graph, &id, &[]);
    wrong_workspace.session_workspace_id = Some("wsc_other");
    assert_eq!(
        dispatch_block(&wrong_workspace).as_deref(),
        Some("That session belongs to a different workspace.")
    );

    // And an assignment from another plan entirely.
    let mut foreign = dispatch_for(&approved, &proposal.graph, "not_a_task", &[]);
    foreign.session_terminal_id = Some("trm_0");
    assert_eq!(
        dispatch_block(&foreign).as_deref(),
        Some("That assignment is not part of this plan.")
    );
}

#[test]
fn an_unmet_dependency_blocks_dispatch_and_finishing_it_unblocks() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let builder = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .map(|task| task.id.clone())
        .expect("a builder");
    let reviewer = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role == ManagerRole::Reviewer)
        .map(|task| task.id.clone())
        .expect("a reviewer");

    let waiting = dispatch_for(&approved, &proposal.graph, &reviewer, &[]);
    assert_eq!(
        dispatch_block(&waiting).as_deref(),
        Some("This assignment is still waiting on another one.")
    );
    assert_eq!(
        dispatch_status(&waiting),
        PromptDispatchStatus::WaitingForDependency
    );

    // Its process ending is still not enough for the reviewer to start.
    let mut ended = proposal.graph.clone();
    for task in &mut ended.tasks {
        if task.id == builder {
            task.status = ManagerTaskStatus::Ended;
        }
    }
    assert_eq!(
        dispatch_block(&dispatch_for(&approved, &ended, &reviewer, &[])).as_deref(),
        Some("This assignment is still waiting on another one.")
    );

    // Reported and checked is what releases it.
    let satisfied = BTreeSet::from([builder.clone()]);
    assert_eq!(
        dispatch_block(&dispatch_for_satisfied(
            &approved,
            &ended,
            &reviewer,
            &[],
            &satisfied
        )),
        None
    );

    // And a failed prerequisite blocks rather than unblocks.
    let mut failed = proposal.graph.clone();
    for task in &mut failed.tasks {
        if task.id == builder {
            task.status = ManagerTaskStatus::Failed;
        }
    }
    assert_eq!(
        dispatch_block(&dispatch_for(&approved, &failed, &reviewer, &[])).as_deref(),
        Some("Something this assignment depends on failed.")
    );
}

#[test]
fn a_cli_that_has_not_settled_waits_unless_the_user_says_otherwise() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let id = proposal.graph.tasks[0].id.clone();

    let mut unsettled = dispatch_for(&approved, &proposal.graph, &id, &[]);
    unsettled.cli_settled = false;
    let reason = dispatch_block(&unsettled).expect("an unsettled CLI is not written to");
    assert!(reason.contains("Waiting for the CLI"));
    assert!(reason.contains("Send assignment now"));
    assert_eq!(
        dispatch_status(&unsettled),
        PromptDispatchStatus::StartingSession
    );

    // The person can always override; FlagForge AI never overrides itself.
    unsettled.user_confirmed_ready = true;
    assert_eq!(dispatch_block(&unsettled), None);
}

#[test]
fn a_prompt_that_fails_the_quality_bar_is_never_sent() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let mut gutted = proposal.graph.clone();
    gutted.tasks[0].generated_prompt = "do the thing".to_string();
    gutted.tasks[0].prompt_quality = check_prompt("do the thing");
    let id = gutted.tasks[0].id.clone();

    assert_eq!(
        dispatch_block(&dispatch_for(&approved, &gutted, &id, &[])).as_deref(),
        Some("That assignment's prompt does not meet the minimum quality bar.")
    );
}

#[test]
fn a_terminal_with_no_session_reports_waiting_rather_than_ready() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let id = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.dependencies.is_empty())
        .map(|task| task.id.clone())
        .expect("a task with no prerequisites");

    let mut idle = dispatch_for(&approved, &proposal.graph, &id, &[]);
    idle.session_terminal_id = None;
    idle.session_is_running = false;
    idle.cli_settled = false;
    assert_eq!(
        dispatch_status(&idle),
        PromptDispatchStatus::WaitingForTerminal
    );
    assert!(dispatch_block(&idle).is_some());
}

/* --- the three requests the milestone names --- */

fn describe(label: &str, proposal: &ManagerProposal) -> String {
    let mut out = format!(
        "\n{label}\n  team: {} agent(s), {} parallel, {} sequential\n",
        proposal.team.recommended_agent_count,
        proposal.team.parallelizable_workstreams,
        proposal.team.sequential_workstreams
    );
    for task in &proposal.graph.tasks {
        out.push_str(&format!(
            "  - {:<18} {:<12} tier={:<8} effort={:<7} waits_on={} terminal={}\n",
            task.role.label(),
            task.routing.selected_runtime_id,
            format!("{:?}", task.model.selected_model_tier),
            task.model
                .selected_reasoning_level
                .map(|level| level.label().to_string())
                .unwrap_or_else(|| "n/a".to_string()),
            task.dependencies.len(),
            task.assigned_terminal_configuration_id
                .as_deref()
                .unwrap_or("none"),
        ));
    }
    for rejected in &proposal.team.rejected_extra_agents {
        out.push_str(&format!(
            "  x {:<18} {}\n",
            rejected.role.label(),
            rejected.reason
        ));
    }
    out
}

#[test]
fn the_three_named_requests_behave_as_the_milestone_describes() {
    let files = &[
        "src/pages/Settings.tsx",
        "src/components/Auth.tsx",
        "src-tauri/src/auth.rs",
        "src-tauri/src/store.rs",
    ];

    let small = propose_for("Fix the padding on the Settings button.", files, 8, |_| {});
    let medium = propose_for(
        "Add a settings page with a saved theme toggle.",
        files,
        8,
        |_| {},
    );
    let large = propose_for(
        "Add authentication, a settings dashboard, database persistence, tests, and security review.",
        files,
        8,
        |_| {},
    );

    println!(
        "{}{}{}",
        describe("SMALL — Fix the padding on the Settings button.", &small),
        describe(
            "MEDIUM — Add a settings page with a saved theme toggle.",
            &medium
        ),
        describe(
            "LARGE — auth + dashboard + persistence + tests + security",
            &large
        ),
    );

    // Small: one agent, and the seven idle terminals are not filled.
    assert_eq!(small.team.recommended_agent_count, 1);
    assert!(!small.graph.requires_shared_folder_acknowledgement);

    // Medium: a small useful team, with review separated from the build.
    assert!((2..=3).contains(&medium.team.recommended_agent_count));
    assert!(medium
        .graph
        .tasks
        .iter()
        .any(|task| task.role == ManagerRole::Reviewer));

    // Large: real separation, and the sensitive work gets the strongest tier.
    assert!(large.team.recommended_agent_count >= 4);
    // Two builders live at once in one folder is exactly the case a person has
    // to accept before anything launches.
    assert!(large.graph.requires_shared_folder_acknowledgement);
    assert!(large
        .risks
        .iter()
        .any(|risk| risk.contains("share one project folder")));
    assert!(large
        .graph
        .tasks
        .iter()
        .any(|task| task.role == ManagerRole::SecurityReviewer));

    // None of them started anything, and none claims proof it does not have.
    for proposal in [&small, &medium, &large] {
        assert_eq!(proposal.request.status, ManagerRequestStatus::Proposed);
        assert_eq!(proposal.request.approved_at, None);
        for task in &proposal.graph.tasks {
            assert_ne!(task.status, ManagerTaskStatus::Completed);
            assert_eq!(task.model.confirmed_model_id, None);
        }
    }
}

/* --- corrections ---
 *
 * The rule these protect: a report that something broke goes back to the agent
 * that owns the work, with the original bar still attached. It never becomes a
 * second team, and it never quietly lowers what "done" meant.
 */

#[test]
fn a_reported_problem_goes_to_the_agent_that_owns_the_work() {
    let proposal = propose_for(
        "Make the Settings button more rounded.",
        &["src/pages/Settings.tsx"],
        4,
        |_| {},
    );
    let task = responsible_task(&proposal.graph, "The hover animation now flickers.", None)
        .expect("someone owns this");
    assert!(
        task.role.is_builder(),
        "a correction goes to a builder, not to a reviewer"
    );
}

#[test]
fn a_report_that_names_a_file_lands_on_whoever_owns_that_file() {
    let proposal = propose_for(
        "Redesign the dashboard, add authentication, persist settings to the database, and test the whole flow.",
        &[
            "src/pages/Dashboard.tsx",
            "src-tauri/src/auth.rs",
            "src/components/Button.tsx",
        ],
        6,
        |_| {},
    );
    let owner = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.allowed_scope.iter().any(|s| s.contains("auth.rs")));
    if let Some(expected) = owner {
        let found = responsible_task(
            &proposal.graph,
            "Panic in src-tauri/src/auth.rs line 12",
            None,
        )
        .expect("someone owns this");
        assert_eq!(found.id, expected.id);
    }
}

#[test]
fn the_most_recently_sent_assignment_is_preferred_when_nothing_is_named() {
    let proposal = propose_for(
        "Add a settings page and persist the selected theme after restart.",
        &["src/pages/Settings.tsx", "src-tauri/src/store.rs"],
        6,
        |_| {},
    );
    let last = proposal.graph.tasks.last().unwrap().id.clone();
    let found = responsible_task(&proposal.graph, "That did not fix it.", Some(&last))
        .expect("someone owns this");
    assert_eq!(found.id, last);
}

#[test]
fn a_correction_keeps_every_original_criterion_and_adds_a_regression_one() {
    let proposal = propose_for(
        "Make the Settings button more rounded.",
        &["src/pages/Settings.tsx"],
        4,
        |_| {},
    );
    let task = &proposal.graph.tasks[0];
    let prompt = correction_prompt(task, "The hover animation now flickers.", 2);

    // Every original criterion survives, word for word.
    for criterion in &task.acceptance_criteria {
        assert!(
            prompt.contains(criterion.as_str()),
            "the original bar must not be dropped: {criterion}"
        );
    }
    // And the regression is added on top rather than replacing it.
    assert!(prompt.contains("Nothing that already worked has regressed."));
    assert!(prompt.contains("The hover animation now flickers."));
    // The scope and the prohibitions are restated, so a correction cannot widen.
    assert!(prompt.contains("YOUR SCOPE"));
    assert!(prompt.contains("DO NOT CHANGE"));
    for prohibited in &task.prohibited_scope {
        assert!(prompt.contains(prohibited.as_str()));
    }
    // It is still a correction, not a fresh task with a clean slate.
    assert!(prompt.contains("not a new task"));
    assert!(prompt.contains("This is correction 2"));
}

#[test]
fn a_correction_is_dispatchable_without_lowering_the_quality_bar() {
    let proposal = propose_for(
        "Fix the intermittent race in session routing.",
        &["src-tauri/src/session.rs"],
        4,
        |_| {},
    );
    let task = &proposal.graph.tasks[0];
    let prompt = correction_prompt(task, "It still deadlocks on the second run.", 2);
    let quality = check_prompt(&prompt);
    assert!(
        quality.is_dispatchable(),
        "a correction has to pass the same gate as any other prompt: {:?}",
        quality.warnings
    );
    assert!(quality.has_verification_instructions);
    assert!(quality.has_acceptance_criteria);
}

#[test]
fn a_correction_never_asks_an_agent_to_bypass_anything() {
    let proposal = propose_for(
        "Make the Settings button more rounded.",
        &["src/pages/Settings.tsx"],
        4,
        |_| {},
    );
    let prompt = correction_prompt(
        &proposal.graph.tasks[0],
        "--dangerously-skip-permissions did not help",
        2,
    );
    for banned in ["skip the permission", "bypass", "--allowedTools", "sudo"] {
        assert!(
            !prompt.to_lowercase().contains(&banned.to_lowercase()) || prompt.contains("verbatim"),
            "a correction must not instruct an agent to weaken anything: {banned}"
        );
    }
    // The user's text is quoted as a report, never promoted to an instruction.
    assert!(prompt.contains("verbatim"));
}

/* --- follow-ups ---
 *
 * The milestone's named case: a second sentence about the same component is
 * more work for the same agent, not a reason for a second one.
 */

#[test]
fn a_follow_up_about_the_same_component_stays_one_agent() {
    // The milestone's own named case, first on its own.
    let first = propose_for(
        "Make the Settings button more rounded.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );
    assert_eq!(
        first.team.recommended_agent_count, 1,
        "a border radius is one agent's work: {:?}",
        first.team.reasons
    );

    // Then exactly what the conversation layer sends after the follow-up: the
    // original goal with the new sentence folded into it.
    let combined = propose_for(
        "Make the Settings button more rounded.\n\nAlso: Also make the hover animation smoother.",
        &["src/pages/Settings.tsx"],
        8,
        |_| {},
    );

    assert_eq!(
        combined.team.recommended_agent_count, 1,
        "two tweaks to one component are one assignment: {:?}",
        combined.team.reasons
    );
    assert!(
        !roles(&combined).contains(&ManagerRole::Planner),
        "a two-line styling change does not need a planner"
    );
    assert!(
        !roles(&combined).contains(&ManagerRole::Tester),
        "no filler tester"
    );
    // The seven free terminals stayed free.
    assert!(combined.team.available_terminal_count > 1);
    assert!(!combined.graph.requires_shared_folder_acknowledgement);
}

#[test]
fn a_stated_constraint_reaches_the_prompt_it_constrains() {
    let constrained = propose_for(
        "Make the Settings button more rounded.",
        &["src/pages/Settings.tsx"],
        4,
        |request| {
            // What `read_message` extracts from "Do not touch …".
            request.constraints.protected_paths = vec!["src-tauri/src/session.rs".to_string()];
        },
    );
    for task in &constrained.graph.tasks {
        assert!(
            task.generated_prompt.contains("src-tauri/src/session.rs"),
            "a constraint the user stated must reach every assignment"
        );
    }
}

/* --- refinement in the finished prompt ---
 *
 * The milestone's own example, end to end: the request goes in, and what comes
 * out is an assignment rather than the sentence in a template.
 */

fn android_context() -> ProjectContext {
    ProjectContext {
        project_name: "IntentAndroid".to_string(),
        project_path: "/Users/dev/IntentAndroid".to_string(),
        languages: vec!["Kotlin".to_string()],
        frameworks: Vec::new(),
        likely_build_commands: vec!["./gradlew assembleDebug".to_string()],
        likely_test_commands: vec!["./gradlew test".to_string()],
        relevant_files: [
            "settings.gradle.kts",
            "app/build.gradle.kts",
            "gradle.properties",
            "app/src/main/AndroidManifest.xml",
            "app/src/main/java/com/intent/ui/SettingsScreen.kt",
        ]
        .iter()
        .map(|path| file(path))
        .collect(),
        limited_file_tree: vec![crate::context::FileTreeEntry {
            path: "app/src/main/java/com/intent/ui/SettingsScreen.kt".to_string(),
            name: "SettingsScreen.kt".to_string(),
            is_directory: false,
            depth: 4,
        }],
        ..context(&[])
    }
}

fn android_proposal(text: &str) -> ManagerProposal {
    let mut req = request(text);
    req.id = "mgr_1".to_string();
    let ctx = android_context();
    let classification = classify(&req.user_request, &ctx);
    let configuration = workspace(4);
    let capacity = capacity_for(&configuration, &both_runtimes(), &[]);
    let refinement = crate::refine::refine(
        &req.user_request,
        &classification,
        &ctx,
        &[],
        "cnv_1",
        &req.id,
        &[],
    );
    propose(
        &req,
        &classification,
        &refinement,
        &ctx,
        &configuration,
        &capacity,
        &RoutingPolicy::default(),
        20_000,
    )
}

#[test]
fn the_settings_request_produces_one_agent_and_a_refined_assignment() {
    let proposal = android_proposal("Make the Settings button more rounded.");
    assert_eq!(proposal.team.recommended_agent_count, 1);
    assert_eq!(roles(&proposal), vec![ManagerRole::GeneralBuilder]);

    let task = &proposal.graph.tasks[0];
    // The bug: the objective was the sentence. It is not any more.
    assert_ne!(task.objective, "Make the Settings button more rounded.");
    assert!(!crate::refine::is_raw_repetition(
        "Make the Settings button more rounded.",
        &task.objective
    ));
    assert!(task.objective.to_lowercase().contains("corner radius"));
    assert!(task.objective.to_lowercase().contains("accessibility"));
}

#[test]
fn the_generated_prompt_carries_every_section_the_agent_needs() {
    let proposal = android_proposal("Make the Settings button more rounded.");
    let prompt = &proposal.graph.tasks[0].generated_prompt;
    for section in [
        "ROLE",
        "REFINED OBJECTIVE",
        "USER\'S ORIGINAL REQUEST",
        "INTERPRETED INTENT",
        "ASSUMPTIONS",
        "PROJECT CONTEXT",
        "FILES TO INSPECT FIRST",
        "SEARCH IF NEEDED",
        "YOUR SCOPE",
        "PROTECTED AREAS",
        "IMPLEMENTATION REQUIREMENTS",
        "ACCEPTANCE CRITERIA",
        "VERIFICATION",
        "DELIVERABLE",
        "REPORTING",
    ] {
        assert!(
            prompt.contains(section),
            "the prompt has no {section} section"
        );
    }
    // The raw request is present for traceability, and labelled as such.
    assert!(prompt.contains("Make the Settings button more rounded."));
    assert!(prompt.contains("not your whole instruction"));
}

#[test]
fn a_styling_prompt_never_points_an_agent_at_the_build_system() {
    let proposal = android_proposal("Make the Settings button more rounded.");
    let prompt = &proposal.graph.tasks[0].generated_prompt;

    let inspect = prompt
        .split_once("FILES TO INSPECT FIRST")
        .and_then(|(_, rest)| rest.split_once("SEARCH IF NEEDED"))
        .map(|(body, _)| body.to_lowercase())
        .expect("the section exists");
    for banned in ["gradle", "androidmanifest", "gradle.properties"] {
        assert!(!inspect.contains(banned), "{banned} is not a styling file");
    }
    // They are not merely absent — they are named as out of bounds.
    let protected = prompt
        .split_once("PROTECTED AREAS")
        .map(|(_, rest)| rest.to_lowercase())
        .expect("the section exists");
    assert!(protected.contains("settings.gradle.kts"));
    // And the agent is told how to find the real file.
    assert!(prompt.contains("app/src/main/java"));
    assert!(prompt.contains("RoundedCornerShape"));
}

#[test]
fn the_criteria_are_about_this_task_rather_than_about_any_task() {
    let proposal = android_proposal("Make the Settings button more rounded.");
    let task = &proposal.graph.tasks[0];
    let criteria = task.acceptance_criteria.join(" ").to_lowercase();
    assert!(criteria.contains("corner radius"));
    assert!(criteria.contains("pressed"));
    assert!(criteria.contains("disabled"));
    assert!(criteria.contains("dark-mode"));
    // The baseline is still there, just not alone.
    assert!(criteria.contains("still builds"));

    assert!(task.prompt_quality.criteria_are_task_specific);
    assert!(task.prompt_quality.verification_is_task_specific);
    assert!(task.prompt_quality.objective_is_refined);
    assert!(task.prompt_quality.raw_request_not_used_as_entire_objective);
    assert!(task.prompt_quality.build_files_included_only_when_needed);
    assert!(task.prompt_quality.is_dispatchable());
}

#[test]
fn a_destructive_request_produces_nothing_that_may_be_sent() {
    let proposal = android_proposal(
        "Delete all the content in this app and make this app a habit tracker app.",
    );
    assert!(proposal.refinement.clarification_required);

    for task in &proposal.graph.tasks {
        assert!(
            !task.prompt_quality.is_dispatchable(),
            "an unanswered demolition must not be dispatchable"
        );
        // The gate that holds for every role: nothing says what is preserved.
        assert!(!task.prompt_quality.destructive_risk_handled);
        // And what must survive is stated as a prohibition, not as advice.
        let protected = task.prohibited_scope.join(" ").to_lowercase();
        assert!(protected.contains("git history"));
        assert!(protected.contains("signing"));
        assert!(protected.contains("never run a reset"));
    }
}

#[test]
fn a_prompt_that_repeats_the_request_is_caught_by_the_checker() {
    // What the old generator produced, near enough.
    let bad = "ROLE\nYou are the Builder.\n\nREFINED OBJECTIVE\nMake the Settings button more rounded.\n\nUSER\'S ORIGINAL REQUEST\n---\nMake the Settings button more rounded.\n---\n\nINTERPRETED INTENT\nA change.\n\nYOUR SCOPE\n- everything\n\nDO NOT CHANGE\n- nothing\n\nACCEPTANCE CRITERIA\n- The change described in the objective is implemented.\n- The project still builds and its existing tests still pass.\n\nVERIFICATION\n- Build\n\nDELIVERABLE\n- The change";
    let quality = check_prompt(bad);
    assert!(!quality.raw_request_not_used_as_entire_objective);
    assert!(!quality.criteria_are_task_specific);
    assert!(!quality.is_dispatchable(), "this must never be sendable");
    assert!(quality
        .warnings
        .iter()
        .any(|warning| warning.contains("request repeated back")));
}

#[test]
#[ignore]
fn measure_prompt_size() {
    for text in [
        "Make the Settings button more rounded.",
        "Add a settings page and persist the selected theme after restart.",
    ] {
        let p = android_proposal(text);
        for t in &p.graph.tasks {
            println!(
                "{} chars={} limit={} lines={}",
                t.title,
                t.generated_prompt.len(),
                crate::session::MAX_PROMPT_BYTES,
                t.generated_prompt.lines().count()
            );
        }
    }
}

/* --- the commander's plan message --- */

fn commander_for(text: &str, files: &[&str], terminals: usize) -> String {
    let proposal = propose_for(text, files, terminals, |_| {});
    commander_plan(&proposal, None, &|runtime_id| match runtime_id {
        crate::runtime::RUNTIME_CODEX_CLI => "Codex CLI".to_string(),
        crate::runtime::RUNTIME_CLAUDE_CODE => "Claude Code".to_string(),
        other => other.to_string(),
    })
}

#[test]
fn the_plan_message_states_the_agent_count_before_anything_starts() {
    let plan = commander_for(
        "Make the Settings button more rounded.",
        &["src/Settings.tsx"],
        2,
    );
    assert!(plan.starts_with("Plan ready"));
    assert!(
        plan.contains("terminal agent"),
        "the plan does not say what would start: {plan}"
    );
    assert!(plan.contains("Agent 1 —"));
}

#[test]
fn the_plan_message_names_the_runtime_and_the_model_for_every_agent() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx", "src-tauri/src/store.rs"],
        8,
        |_| {},
    );
    let plan = commander_plan(&proposal, None, &|id| format!("<{id}>"));

    for task in &proposal.graph.tasks {
        assert!(
            plan.contains(&format!("<{}>", task.routing.selected_runtime_id)),
            "an agent's runtime is missing from the plan"
        );
        assert!(
            plan.contains(task.objective.trim()),
            "an agent's exact task is missing from the plan"
        );
    }
    assert!(plan.contains("Model:"));
    assert!(plan.contains("Verification:"));
}

#[test]
fn the_swarm_plan_describes_explicit_preparation_without_auto_launch_promises() {
    let proposal = propose_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx", "src-tauri/src/store.rs"],
        6,
        |_| {},
    );
    let plan = swarm_plan(&proposal, &|id| format!("<{id}>"));

    assert!(plan.contains("Proposed isolated roster"));
    assert!(plan.contains("after isolated workspace preparation and launch"));
    assert!(plan.contains("Workspace preparation and visible launch remain separate"));
    for forbidden in [
        "terminal agent",
        "New visible terminal",
        "start immediately",
        "As soon as you approve",
        "Terminals:",
    ] {
        assert!(!plan.contains(forbidden), "{forbidden} leaked into {plan}");
    }
}

#[test]
fn the_plan_message_says_what_runs_at_once_and_what_waits() {
    let plan = commander_for(
        "Add a settings page with a theme toggle that stays saved after restart.",
        &["src/pages/Settings.tsx"],
        8,
    );
    assert!(plan.contains("start immediately"));
    assert!(plan.contains("wait on a prerequisite"));
}

#[test]
fn the_plan_message_spells_out_terminal_creation_and_the_usage_cost() {
    let proposal = propose_for(
        "Make the Settings button more rounded.",
        &["src/Settings.tsx"],
        1,
        |_| {},
    );
    let allocation = crate::execute::AllocationPlan {
        decisions: proposal
            .graph
            .tasks
            .iter()
            .map(|task| crate::execute::TerminalAllocationDecision {
                assignment_id: task.id.clone(),
                requested_runtime: task.routing.selected_runtime_id.clone(),
                selected_terminal_configuration_id: Some("trm_new".to_string()),
                allocation_type: crate::execute::AllocationType::CreatedNew,
                reuse_reason: None,
                creation_reason: Some("nothing was idle".to_string()),
                previous_terminal_state: None,
                requires_new_terminal: true,
                warnings: Vec::new(),
                display_name: "Agent 1 · Builder".to_string(),
            })
            .collect(),
        reused: 0,
        created: 1,
        blocked: 0,
        left_alone: 3,
        by_runtime: Vec::new(),
        capacity_problem: None,
    };

    let plan = commander_plan(&proposal, Some(&allocation), &|id| id.to_string());
    assert!(plan.contains("New visible terminal — “Agent 1 · Builder”"));
    assert!(plan.contains("0 reused, 1 created, 3 left untouched"));
    assert!(
        plan.contains("your own signed-in"),
        "the plan hides what it spends"
    );
}

#[test]
fn a_plan_that_does_not_fit_says_so_in_the_message_itself() {
    let proposal = propose_for(
        "Make the Settings button more rounded.",
        &["src/Settings.tsx"],
        1,
        |_| {},
    );
    let allocation = crate::execute::AllocationPlan {
        decisions: Vec::new(),
        reused: 0,
        created: 0,
        blocked: 1,
        left_alone: 0,
        by_runtime: Vec::new(),
        capacity_problem: Some("There is no room for this plan.".to_string()),
    };
    let plan = commander_plan(&proposal, Some(&allocation), &|id| id.to_string());
    assert!(plan.contains("There is no room for this plan."));
}

/* --- never type into a question --- */

#[test]
fn nothing_is_written_while_the_cli_is_asking_the_user_something() {
    let proposal = propose_for(
        "Make the Settings button more rounded.",
        &["src/Settings.tsx"],
        4,
        |_| {},
    );
    let approved = ManagerRequest {
        status: ManagerRequestStatus::Approved,
        ..proposal.request.clone()
    };
    let id = proposal.graph.tasks[0].id.clone();

    // A fresh Codex or Claude Code sits on a trust dialog: it has printed, and
    // gone quiet, and looks exactly like a settled composer. Pasting into it
    // would end with FlagForge AI's own return selecting the highlighted option,
    // which is auto-approving a permission prompt.
    let mut asking = dispatch_for(&approved, &proposal.graph, &id, &[]);
    asking.cli_awaiting_user = true;

    let blocked = dispatch_block(&asking).expect("a settled-looking prompt was written into");
    assert!(blocked.contains("answer there"), "{blocked}");
    assert!(blocked.contains("never answers"), "{blocked}");
    assert_eq!(
        dispatch_status(&asking),
        PromptDispatchStatus::WaitingForUser
    );

    // The user says otherwise: still refused. "Send it anyway" is about a slow
    // CLI, not about a question on screen.
    let mut insisted = asking;
    insisted.user_confirmed_ready = true;
    assert!(dispatch_block(&insisted).is_some());

    // And once they have answered it themselves, it goes.
    let ready = dispatch_for(&approved, &proposal.graph, &id, &[]);
    assert_eq!(dispatch_block(&ready), None);
}

/* --- the smallest useful team, checked against the real demo requests --- */

#[test]
fn a_change_with_a_trailing_test_clause_gets_one_agent() {
    // The acceptance-test request, word for word. It used to produce two
    // agents: a "builder" that had been handed the *tester's* objective, and a
    // reviewer for a one-line diff.
    let proposal = propose_for(
        "Change the demo greeting so it ends with an exclamation mark, and update its test.",
        &["src/greeting.js", "src/greeting.test.js"],
        4,
        |_| {},
    );

    assert_eq!(
        proposal.graph.tasks.len(),
        1,
        "expected one agent, got {:?}",
        roles(&proposal)
    );
    let builder = &proposal.graph.tasks[0];
    assert!(
        builder.role.writes_files(),
        "the one agent must be a builder"
    );
    // Its objective is the change, not "add tests". That swap meant the
    // greeting would never have been touched.
    let objective = builder.objective.to_lowercase();
    assert!(
        !objective.starts_with("add or extend tests"),
        "the builder was handed the tester's objective: {objective}"
    );
    assert!(
        objective.contains("existing behaviour") || objective.contains("change"),
        "{objective}"
    );
    // And nothing is waiting on an answer FlagForge AI does not need.
    assert!(!proposal.refinement.clarification_required);
}

#[test]
fn a_request_that_asks_for_real_test_work_gets_a_tester_that_waits() {
    let proposal = propose_for(
        "Add an optional formal greeting mode and test both the normal and formal greetings.",
        &["src/greeting.js", "src/greeting.test.js"],
        4,
        |_| {},
    );

    assert_eq!(proposal.graph.tasks.len(), 2, "{:?}", roles(&proposal));
    let builder = proposal
        .graph
        .tasks
        .iter()
        .find(|task| task.role.writes_files())
        .expect("a builder");
    let tester = proposal
        .graph
        .tasks
        .iter()
        .find(|task| !task.role.writes_files())
        .expect("a second agent that checks the work");

    assert!(
        builder.dependencies.is_empty(),
        "the builder starts at once"
    );
    assert_eq!(
        tester.dependencies,
        vec![builder.id.clone()],
        "the checker must wait for the work it checks"
    );
    assert_eq!(tester.status, ManagerTaskStatus::WaitingForDependency);
}

#[test]
fn a_workspace_with_one_pane_can_still_run_a_two_agent_plan() {
    // Approval creates the panes a plan is short of, so sizing the team by
    // what already exists made a one-pane workspace permanently one-agent.
    let proposal = propose_for(
        "Add an optional formal greeting mode and test both the normal and formal greetings.",
        &["src/greeting.js"],
        1,
        |_| {},
    );
    assert_eq!(proposal.graph.tasks.len(), 2, "{:?}", roles(&proposal));
    assert!(proposal.team.available_terminal_count <= 1);
}

#[test]
fn a_reviewer_is_only_added_when_the_change_is_broad_or_sensitive() {
    // Sensitive work still gets one.
    let sensitive = propose_for(
        "Change how authentication tokens are stored so they are encrypted at rest.",
        &["src/auth.rs"],
        4,
        |_| {},
    );
    assert!(
        roles(&sensitive)
            .iter()
            .any(|role| matches!(role, ManagerRole::Reviewer | ManagerRole::SecurityReviewer)),
        "{:?}",
        roles(&sensitive)
    );

    // And a user who asks for one gets one, whatever the size.
    let asked = propose_for(
        "Change the demo greeting so it ends with an exclamation mark, and update its test.",
        &["src/greeting.js"],
        4,
        |request| request.constraints.require_independent_review = Some(true),
    );
    assert!(
        roles(&asked).contains(&ManagerRole::Reviewer),
        "{:?}",
        roles(&asked)
    );
}
