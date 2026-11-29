use super::*;
use crate::classify::{ModelTier, TaskComplexity};
use crate::manager::{
    AgentModelDecision, BudgetPreference, ManagerConstraints, ManagerRequest, ManagerRequestStatus,
    ManagerTaskGraph, RuntimeRoutingDecision,
};
use crate::testutil::TempDir;
use std::fs;

fn git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn repository() -> TempDir {
    let dir = TempDir::new("swarm-worktree");
    git(dir.path(), &["init"]);
    git(
        dir.path(),
        &["config", "user.email", "proofstack@example.test"],
    );
    git(dir.path(), &["config", "user.name", "FlagForge AI Test"]);
    fs::write(dir.path().join("README.md"), "safe\n").unwrap();
    git(dir.path(), &["add", "README.md"]);
    git(dir.path(), &["commit", "-m", "base"]);
    dir
}

fn task(id: &str, role: ManagerRole, title: &str) -> ManagerTask {
    let prompt = "ROLE\nBuilder\n\nREFINED OBJECTIVE\nDo bounded work in src/app.ts.\n\nYOUR SCOPE\nsrc/app.ts\n\nACCEPTANCE CRITERIA\nThe requested behavior works.\n\nVERIFICATION\nRun the project tests.\n\nDELIVERABLE\nCode and tests.".to_string();
    ManagerTask {
        id: id.to_string(),
        manager_request_id: "req1".to_string(),
        title: title.to_string(),
        objective: "Do the bounded work.".to_string(),
        role,
        status: crate::manager::ManagerTaskStatus::Ready,
        priority: 0,
        dependencies: Vec::new(),
        can_run_in_parallel: true,
        estimated_complexity: TaskComplexity::Low,
        estimated_files: 1,
        relevant_files: vec!["src/app.ts".to_string()],
        allowed_scope: vec!["src".to_string()],
        prohibited_scope: Vec::new(),
        acceptance_criteria: vec!["Works".to_string()],
        expected_deliverables: vec!["Code".to_string()],
        proof_requirements: vec!["Tests".to_string()],
        assigned_terminal_configuration_id: None,
        routing: RuntimeRoutingDecision {
            selected_runtime_id: "codex-cli".to_string(),
            selected_runtime_reason: "test".to_string(),
            fallback_runtime_id: None,
            confidence: 1.0,
            runtime_capabilities_used: Vec::new(),
        },
        model: AgentModelDecision {
            runtime_id: "codex-cli".to_string(),
            recommended_model_id: None,
            selected_model_tier: ModelTier::Balanced,
            selected_reasoning_level: None,
            fallback_model_id: None,
            reasons: Vec::new(),
            confidence: 1.0,
            estimated_context_size: 1,
            upgrade_conditions: Vec::new(),
            source: "test".to_string(),
            confirmed_model_id: None,
            confirmed_reasoning_level: None,
            launch_notes: Vec::new(),
        },
        prompt_quality: crate::manager::check_prompt(&prompt),
        generated_prompt: prompt,
        prompt_version: 1,
    }
}

fn proposal(tasks: Vec<ManagerTask>) -> SwarmProposalRecord {
    let request = ManagerRequest {
        id: "req1".to_string(),
        workspace_configuration_id: "swarm1".to_string(),
        project_id: "project1".to_string(),
        user_request: "Build it".to_string(),
        created_at: 1,
        updated_at: 1,
        status: ManagerRequestStatus::Approved,
        constraints: ManagerConstraints::default(),
        maximum_agents: Some(6),
        user_budget_preference: BudgetPreference::Balanced,
        shared_folder_acknowledged: false,
        approved_at: Some(1),
    };
    SwarmProposalRecord {
        id: "proposal1".to_string(),
        workspace_configuration_id: "swarm1".to_string(),
        manager_request_id: "req1".to_string(),
        version: 1,
        status: SwarmProposalStatus::Approved,
        request,
        graph: ManagerTaskGraph {
            manager_request_id: "req1".to_string(),
            tasks,
            criterion_assignments: Vec::new(),
            requires_shared_folder_acknowledgement: false,
            shared_folder_notes: Vec::new(),
        },
        created_at: 1,
        approved_at: Some(1),
    }
}

#[test]
fn creates_one_worktree_per_writable_task_and_none_for_reviewers() {
    let repo = repository();
    let managed = TempDir::new("managed-worktrees");
    let proposal = proposal(vec![
        task("builder1", ManagerRole::GeneralBuilder, "Build UI"),
        task("review1", ManagerRole::Reviewer, "Review UI"),
    ]);
    let records = prepare(repo.path(), managed.path(), &proposal, None, &[]).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].task_id, "builder1");
    assert!(Path::new(&records[0].path).exists());
    assert!(records[0].branch.starts_with("ps/swarm1/builder1-"));
}

#[test]
fn task_ids_with_the_same_generated_prefix_get_distinct_worktree_paths() {
    let repo = repository();
    let managed = TempDir::new("distinct-managed-worktrees");
    let proposal = proposal(vec![
        task("mgr_1785624570914_t0", ManagerRole::GeneralBuilder, "Build"),
        task("mgr_1785624570914_t1", ManagerRole::Tester, "Test"),
    ]);
    let records = prepare(repo.path(), managed.path(), &proposal, None, &[]).unwrap();
    assert_eq!(records.len(), 2);
    assert_ne!(records[0].path, records[1].path);
    assert!(records
        .iter()
        .all(|record| Path::new(&record.path).exists()));
}

#[test]
fn preparation_rolls_back_items_created_before_a_later_failure() {
    let repo = repository();
    let managed = TempDir::new("rollback-managed");
    let proposal = proposal(vec![
        task("builder1", ManagerRole::GeneralBuilder, "First change"),
        task("builder2", ManagerRole::GeneralBuilder, "Second change"),
    ]);
    let first_branch = branch_name(&proposal, &proposal.graph.tasks[0]);
    let second_branch = branch_name(&proposal, &proposal.graph.tasks[1]);
    git(repo.path(), &["branch", &second_branch, "HEAD"]);

    assert!(prepare(repo.path(), managed.path(), &proposal, None, &[]).is_err());
    assert!(!managed.path().join("swarm1").join("builder1").exists());
    assert!(!run_git(
        repo.path(),
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{first_branch}")
        ],
    )
    .unwrap()
    .status
    .success());
    assert!(run_git(
        repo.path(),
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{second_branch}")
        ],
    )
    .unwrap()
    .status
    .success());
}

#[test]
fn hostile_titles_only_produce_allowlisted_slugs() {
    let value = safe_slug("../../OWNED && rm -rf / 💥");
    assert_eq!(value, "owned-rm-rf");
    assert!(value.chars().all(|ch| ch.is_ascii_lowercase() || ch == '-'));
}

#[test]
fn dirty_checkout_requires_exact_head_acknowledgement() {
    let repo = repository();
    fs::write(repo.path().join("README.md"), "dirty\n").unwrap();
    let managed = TempDir::new("dirty-managed");
    let proposal = proposal(vec![task("builder1", ManagerRole::GeneralBuilder, "Build")]);
    let error = prepare(repo.path(), managed.path(), &proposal, None, &[]).unwrap_err();
    assert!(error.contains("primary checkout has changes"));
    let view = preview(repo.path(), &proposal, &[]).unwrap();
    let ack = DirtyCheckoutAcknowledgement {
        workspace_configuration_id: "swarm1".to_string(),
        proposal_id: "proposal1".to_string(),
        proposal_version: 1,
        base_commit: view.base_commit,
        dirty_files: view.dirty_files,
        acknowledged_at: 2,
    };
    assert_eq!(
        prepare(repo.path(), managed.path(), &proposal, Some(&ack), &[])
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn containment_rejects_symlink_escape() {
    let root = TempDir::new("contain-root");
    let outside = TempDir::new("contain-outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.path(), root.path().join("escape")).unwrap();
    #[cfg(unix)]
    assert!(contained(root.path(), &root.path().join("escape")).is_err());
}

#[test]
fn cleanup_preserves_unmerged_branch_and_never_forces() {
    let repo = repository();
    let managed = TempDir::new("cleanup-managed");
    let proposal = proposal(vec![task("builder1", ManagerRole::GeneralBuilder, "Build")]);
    let mut record = prepare(repo.path(), managed.path(), &proposal, None, &[])
        .unwrap()
        .remove(0);
    fs::write(Path::new(&record.path).join("work.txt"), "work\n").unwrap();
    git(Path::new(&record.path), &["add", "work.txt"]);
    git(Path::new(&record.path), &["commit", "-m", "work"]);
    assert!(cleanup(repo.path(), managed.path(), &mut record, false).is_err());
    cleanup(repo.path(), managed.path(), &mut record, true).unwrap();
    assert_eq!(record.state, WorktreeState::Preserved);
    assert!(!Path::new(&record.path).exists());
    assert!(run_git(
        repo.path(),
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{}", record.branch)
        ]
    )
    .unwrap()
    .status
    .success());
}

#[test]
fn deletion_preflight_rejects_dirty_worktree_without_removing_anything() {
    let repo = repository();
    let managed = TempDir::new("delete-preflight-managed");
    let proposal = proposal(vec![task("builder1", ManagerRole::GeneralBuilder, "Build")]);
    let record = prepare(repo.path(), managed.path(), &proposal, None, &[])
        .unwrap()
        .remove(0);
    let path = Path::new(&record.path);
    fs::write(path.join("uncommitted.txt"), "keep me\n").unwrap();

    let error = cleanup_preflight(repo.path(), managed.path(), &record, true).unwrap_err();
    assert!(error.contains("uncommitted changes"));
    assert!(path.exists());
    assert_eq!(
        fs::read_to_string(path.join("uncommitted.txt")).unwrap(),
        "keep me\n"
    );
}

#[test]
fn orphan_scan_discovers_but_does_not_delete() {
    let repo = repository();
    let managed = TempDir::new("orphan-managed");
    let orphan = managed.path().join("orphan");
    git(
        repo.path(),
        &[
            "worktree",
            "add",
            "-b",
            "ps/test/orphan",
            &orphan.to_string_lossy(),
            "HEAD",
        ],
    );
    let found = scan_orphans(repo.path(), managed.path(), &[]).unwrap();
    assert_eq!(found.len(), 1);
    assert!(orphan.exists());
}

#[test]
fn verified_branch_can_integrate_and_rollback_without_rewriting_history() {
    let repo = repository();
    let managed = TempDir::new("integration-managed");
    let proposal = proposal(vec![task("builder1", ManagerRole::GeneralBuilder, "Build")]);
    let record = prepare(repo.path(), managed.path(), &proposal, None, &[])
        .unwrap()
        .remove(0);
    fs::write(Path::new(&record.path).join("work.txt"), "verified\n").unwrap();
    git(Path::new(&record.path), &["add", "work.txt"]);
    git(Path::new(&record.path), &["commit", "-m", "verified work"]);
    let pre = head(repo.path()).unwrap();
    let integration =
        prepare_integration(repo.path(), managed.path(), "swarm1", "run1", &pre).unwrap();
    merge_branch(Path::new(&integration.path), &record.branch).unwrap();
    merge_integration_to_target(repo.path(), &integration.branch).unwrap();
    let post = head(repo.path()).unwrap();
    assert_ne!(pre, post);
    assert!(repo.path().join("work.txt").exists());

    let rollback = revert_integration(repo.path(), &pre, &post).unwrap();
    assert_ne!(rollback, pre, "rollback is additive, never a ref rewrite");
    assert!(!repo.path().join("work.txt").exists());
}
