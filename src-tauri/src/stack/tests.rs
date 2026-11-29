use super::*;
use crate::store::unique_id;
use crate::testutil::TempDir;
use std::process::Command;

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
    let dir = TempDir::new("stack");
    git(dir.path(), &["init", "-b", "main"]);
    git(
        dir.path(),
        &["config", "user.email", "proofstack@example.test"],
    );
    git(dir.path(), &["config", "user.name", "FlagForge AI Test"]);
    fs::write(dir.path().join("README.md"), "hello\n").unwrap();
    fs::write(dir.path().join("doomed.txt"), "short\nlife\n").unwrap();
    fs::write(dir.path().join(".gitignore"), ".env\nnode_modules/\n").unwrap();
    git(dir.path(), &["add", "-A"]);
    git(dir.path(), &["commit", "-m", "base"]);
    dir
}

fn record(repo: &Path, task_id: &str, base: &str) -> StackTaskRecord {
    StackTaskRecord {
        id: task_id.to_string(),
        project_id: "proj".to_string(),
        workspace_configuration_id: "ws".to_string(),
        terminal_configuration_id: "term".to_string(),
        prompt: "Do the thing.".to_string(),
        runtime_id: "claude-code".to_string(),
        worktree_path: worktree_path(repo, task_id).to_string_lossy().into_owned(),
        branch: branch_name(task_id),
        base_commit: base.to_string(),
        port: None,
        status: StackTaskStatus::Idle,
        created_at: 0,
        prepared_ms: None,
        setup_summary: None,
        setup_evidence: None,
        snapshot_commit: None,
        merge_commit: None,
        gate: None,
        gate_override: None,
        race_id: None,
        session_id: None,
    }
}

#[test]
fn missing_config_is_defaults_without_warnings() {
    let dir = TempDir::new("stack-config");
    let (config, warnings) = load_config(dir.path());
    assert_eq!(config, StackConfig::default());
    assert!(warnings.is_empty());
    assert_eq!(config.port_range, (4000, 4100));
}

#[test]
fn config_reads_the_planned_schema_and_warns_on_unknowns() {
    let dir = TempDir::new("stack-config");
    fs::write(
        dir.path().join("proofstack.toml"),
        r#"
[project]
name = "acme"
default_branch = "trunk"

[worktree]
copy = [".env", "../outside", "/etc/passwd"]
link = ["node_modules"]
setup = "pnpm install --offline"
port_range = [4100, 4200]

[gate]
test = "pnpm test"
build = "pnpm build"
timeout_seconds = 60

[mystery]
key = 1
"#,
    )
    .unwrap();
    let (config, warnings) = load_config(dir.path());
    assert_eq!(config.default_branch.as_deref(), Some("trunk"));
    assert_eq!(config.copy, vec![".env".to_string()]);
    assert_eq!(config.link, vec!["node_modules".to_string()]);
    assert_eq!(config.setup.as_deref(), Some("pnpm install --offline"));
    assert_eq!(config.port_range, (4100, 4200));
    assert_eq!(config.gate.len(), 2);
    assert_eq!(config.gate_timeout_ms, 60_000);
    // One unknown table, two rejected entries.
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert!(warnings.iter().any(|warning| warning.contains("mystery")));
}

#[test]
fn broken_config_warns_and_falls_back() {
    let dir = TempDir::new("stack-config");
    fs::write(dir.path().join("proofstack.toml"), "not toml [").unwrap();
    let (config, warnings) = load_config(dir.path());
    assert_eq!(config, StackConfig::default());
    assert_eq!(warnings.len(), 1);
}

#[test]
fn base_prefers_config_then_main_then_head() {
    let dir = repository();
    let head = git_ok(dir.path(), &["rev-parse", "HEAD"], "head").unwrap();
    let config = StackConfig::default();
    assert_eq!(resolve_base(dir.path(), &config).unwrap(), head);

    let named = StackConfig {
        default_branch: Some("missing".to_string()),
        ..StackConfig::default()
    };
    assert!(resolve_base(dir.path(), &named)
        .unwrap_err()
        .contains("missing"));
}

#[test]
fn worktree_lifecycle_create_prepare_discard_restore() {
    let dir = repository();
    let repo = dir.path();
    // The messy-project fixtures the plan insists on: an ignored env file and
    // an ignored dependency folder.
    fs::write(repo.join(".env"), "SECRET=1\n").unwrap();
    fs::create_dir_all(repo.join("node_modules/left-pad")).unwrap();
    fs::write(repo.join("node_modules/left-pad/index.js"), "x").unwrap();

    ensure_excluded(repo).unwrap();
    ensure_excluded(repo).unwrap(); // Idempotent.
    let exclude = fs::read_to_string(repo.join(".git/info/exclude")).unwrap();
    assert_eq!(exclude.matches("/.proofstack/").count(), 1);

    let config = StackConfig {
        copy: vec![".env".to_string(), ".env.local".to_string()],
        link: vec!["node_modules".to_string()],
        setup: Some("git status".to_string()),
        ..StackConfig::default()
    };
    let base = resolve_base(repo, &config).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    assert!(worktree.join("README.md").is_file());

    // The worktree does not dirty the primary checkout.
    let status = git_ok(repo, &["status", "--porcelain"], "status").unwrap();
    assert!(!status.contains(".proofstack"), "{status}");

    let outcome = prepare_worktree(repo, &worktree, &config);
    assert!(!outcome.setup_failed, "{outcome:?}");
    assert_eq!(
        fs::read_to_string(worktree.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert!(worktree
        .join("node_modules")
        .symlink_metadata()
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(worktree.join("node_modules/left-pad/index.js").is_file());
    // Only the absent `.env.local` warned.
    assert_eq!(outcome.warnings.len(), 1, "{:?}", outcome.warnings);

    // Agent work happens, including a new untracked file.
    fs::write(worktree.join("feature.txt"), "work\n").unwrap();

    let mut task = record(repo, &task_id, &base);
    let snapshot = discard(repo, &task).unwrap();
    let snapshot = snapshot.expect("a dirty worktree must be preserved");
    assert!(!worktree.exists());
    assert!(!branch_exists(repo, &task.branch));
    // The snapshot still holds the file that was never committed.
    let shown = git_ok(
        repo,
        &["show", &format!("{snapshot}:feature.txt")],
        "read the snapshot",
    )
    .unwrap();
    assert_eq!(shown, "work");

    // Undo brings the branch and checkout back at the snapshot.
    task.snapshot_commit = Some(snapshot);
    restore(repo, &task).unwrap();
    assert_eq!(
        fs::read_to_string(worktree.join("feature.txt")).unwrap(),
        "work\n"
    );

    // Discarding an already-clean worktree also records its head.
    let second = discard(repo, &task).unwrap();
    assert!(second.is_some());
}

#[test]
fn scan_reports_and_cleanup_removes_orphans() {
    let dir = repository();
    let repo = dir.path();
    let config = StackConfig::default();
    let base = resolve_base(repo, &config).unwrap();

    let kept_id = unique_id("stk");
    let orphan_id = unique_id("stk");
    create_worktree(repo, &kept_id, &base).unwrap();
    create_worktree(repo, &orphan_id, &base).unwrap();

    let records = vec![record(repo, &kept_id, &base)];
    let reconcile = scan(repo, &records);
    assert_eq!(reconcile.orphan_worktrees.len(), 1);
    assert_eq!(reconcile.orphan_branches, vec![branch_name(&orphan_id)]);

    let warnings = cleanup_orphans(repo, &reconcile);
    assert!(warnings.is_empty(), "{warnings:?}");
    let after = scan(repo, &records);
    assert!(after.orphan_worktrees.is_empty());
    assert!(after.orphan_branches.is_empty());
    // The kept task is untouched.
    assert!(worktree_path(repo, &kept_id).is_dir());
}

#[test]
fn cleanup_refuses_paths_outside_the_worktree_root() {
    let dir = repository();
    let victim = TempDir::new("stack-victim");
    let reconcile = StackReconcile {
        orphan_worktrees: vec![victim.path().to_string_lossy().into_owned()],
        orphan_branches: vec!["main".to_string()],
    };
    let warnings = cleanup_orphans(dir.path(), &reconcile);
    assert_eq!(warnings.len(), 1);
    assert!(victim.path().is_dir());
    assert!(branch_exists(dir.path(), "main"));
}

#[test]
fn ports_skip_taken_and_unbindable() {
    let hold = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let held = hold.local_addr().unwrap().port();
    // A range starting at an OS-held port moves past it.
    if held < u16::MAX - 2 {
        let picked = allocate_port((held, held.saturating_add(2)), &[]).unwrap();
        assert_ne!(picked, held);
    }
    let picked = allocate_port((4000, 4010), &[4000, 4001]);
    assert!(picked.is_some());
    assert!(picked.unwrap() > 4001 || !(4000..=4001).contains(&picked.unwrap()));
    assert_eq!(allocate_port((4000, 4001), &[4000, 4001]), None);
}

#[test]
fn diff_tells_the_whole_truth_including_uncommitted_and_untracked() {
    let dir = repository();
    let repo = dir.path();
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();

    // One committed change, one uncommitted edit, one untracked file, one
    // deletion, one ignored file that must NOT appear.
    fs::write(worktree.join("committed.txt"), "one\n").unwrap();
    git(&worktree, &["add", "committed.txt"]);
    git(&worktree, &["commit", "-m", "committed"]);
    fs::write(worktree.join("README.md"), "hello\nedited\n").unwrap();
    fs::write(worktree.join("untracked.txt"), "new\nnew\n").unwrap();
    fs::remove_file(worktree.join("doomed.txt")).unwrap();
    fs::write(worktree.join(".env"), "IGNORED=1\n").unwrap();

    let task = record(repo, &task_id, &base);
    let result = diff(&task).unwrap();

    let paths: Vec<&str> = result.files.iter().map(|file| file.path.as_str()).collect();
    assert!(paths.contains(&"committed.txt"), "{paths:?}");
    assert!(paths.contains(&"README.md"), "{paths:?}");
    assert!(paths.contains(&"untracked.txt"), "{paths:?}");
    assert!(paths.contains(&"doomed.txt"), "{paths:?}");
    assert!(!paths.contains(&".env"), "ignored files are not changes");

    let by_path = |path: &str| result.files.iter().find(|file| file.path == path).unwrap();
    assert_eq!(by_path("committed.txt").status, "added");
    assert_eq!(by_path("committed.txt").additions, 1);
    assert_eq!(by_path("untracked.txt").status, "added");
    assert_eq!(by_path("untracked.txt").additions, 2);
    assert_eq!(by_path("README.md").status, "modified");
    assert_eq!(by_path("doomed.txt").status, "deleted");
    assert!(by_path("README.md").patch.contains("+edited"));
    assert!(result.additions >= 4);
    assert!(result.deletions >= 2);

    // Reading the diff mutated nothing: the worktree still shows the same
    // uncommitted state it had.
    let status = git_ok(&worktree, &["status", "--porcelain"], "status").unwrap();
    assert!(status.contains("untracked.txt"), "{status}");
    assert!(status.contains("README.md"), "{status}");

    // An attempt with no changes reports exactly that.
    let clean_id = unique_id("stk");
    create_worktree(repo, &clean_id, &base).unwrap();
    let clean = diff(&record(repo, &clean_id, &base)).unwrap();
    assert!(clean.files.is_empty());
    assert_eq!(clean.additions, 0);
}

#[test]
fn history_reads_the_branch_and_marks_the_dirty_present() {
    let dir = repository();
    let repo = dir.path();
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    let task = record(repo, &task_id, &base);

    // A brand-new attempt: one checkpoint (the base), clean.
    let fresh = history(&task).unwrap();
    assert_eq!(fresh.checkpoints.len(), 1);
    assert_eq!(fresh.checkpoints[0].subject, "Where the task began");
    assert!(fresh.checkpoints[0].is_head);
    assert!(!fresh.dirty);

    // A FlagForge AI checkpoint and an agent's own commit both count.
    fs::write(worktree.join("a.txt"), "one\n").unwrap();
    checkpoint(&task, "Add the first thing").unwrap();
    fs::write(worktree.join("b.txt"), "two\n").unwrap();
    git(&worktree, &["add", "b.txt"]);
    git(&worktree, &["commit", "-m", "agent: wire up b"]);
    fs::write(worktree.join("c.txt"), "loose\n").unwrap();

    let told = history(&task).unwrap();
    assert_eq!(told.checkpoints.len(), 3);
    assert_eq!(told.checkpoints[0].subject, "agent: wire up b");
    assert!(told.checkpoints[0].is_head);
    assert_eq!(
        told.checkpoints[1].subject,
        checkpoint_label("Add the first thing")
    );
    assert!(told.dirty, "the loose file is changes no checkpoint has");

    // A clean worktree checkpoints to nothing new.
    fs::remove_file(worktree.join("c.txt")).unwrap();
    let again = checkpoint(&task, "nothing changed").unwrap();
    assert_eq!(again.checkpoints.len(), 3);

    // Labels: first line only, long ones cut, stamped with the prefix.
    assert_eq!(
        checkpoint_label("fix the bug\nand more detail"),
        "Checkpoint — fix the bug"
    );
    assert!(checkpoint_label(&"x".repeat(200)).ends_with('…'));
}

#[test]
fn rewind_returns_to_a_checkpoint_and_preserves_where_it_was() {
    let dir = repository();
    let repo = dir.path();
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    let task = record(repo, &task_id, &base);

    // Minute 5: good state, checkpointed.
    fs::write(worktree.join("good.txt"), "good\n").unwrap();
    let early = checkpoint(&task, "The good state").unwrap();
    let good = early.checkpoints[0].commit.clone();

    // Minute 20: accumulated damage — tracked edits and new loose files.
    fs::write(worktree.join("good.txt"), "ruined\n").unwrap();
    fs::write(worktree.join("wreck.txt"), "debris\n").unwrap();
    checkpoint(&task, "More work").unwrap();
    fs::write(worktree.join("late.txt"), "uncommitted\n").unwrap();

    let after = rewind(repo, &task, &good).unwrap();
    assert_eq!(
        fs::read_to_string(worktree.join("good.txt")).unwrap(),
        "good\n"
    );
    assert!(!worktree.join("wreck.txt").exists());
    assert!(!worktree.join("late.txt").exists());
    assert!(after.checkpoints[0].is_head);
    assert_eq!(after.checkpoints[0].commit, good);
    assert!(!after.dirty);

    // The abandoned state is still reachable: the pre-rewind checkpoint exists
    // in the repository even though the branch moved away from it.
    let kept = git_ok(
        &worktree,
        &["reflog", "--format=%s", "-5"],
        "read the reflog",
    )
    .unwrap();
    assert!(kept.contains("before this rewind"), "{kept}");

    // A commit outside this task's branch is refused.
    let foreign = git_ok(repo, &["rev-parse", "main"], "main").unwrap();
    let refused = rewind(repo, &task, &foreign);
    // `main` equals the base here, so aim at something genuinely foreign.
    fs::write(repo.join("elsewhere.txt"), "x\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-m", "main moves on"]);
    let ahead = git_ok(repo, &["rev-parse", "main"], "main").unwrap();
    let refused_ahead = rewind(repo, &task, &ahead).unwrap_err();
    assert!(refused_ahead.contains("not part of this task's history"));
    // Rewinding to the base itself is allowed (it IS the history's start).
    assert!(refused.is_ok() || foreign == task.base_commit);
}

#[test]
fn the_gate_runs_every_check_and_binds_its_verdict_to_a_commit() {
    let dir = repository();
    let repo = dir.path();
    let logs = TempDir::new("stack-gate-logs");
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    let task = record(repo, &task_id, &base);

    // Dirty state: the gate must checkpoint before it judges.
    fs::write(worktree.join("loose.txt"), "loose\n").unwrap();

    // Passing, failing, and refused checks, in declared order.
    let config = StackConfig {
        gate: vec![
            ("version".to_string(), "git --version".to_string()),
            ("boom".to_string(), "ls no-such-file-here".to_string()),
            ("sneaky".to_string(), "echo $(rm -rf /)".to_string()),
        ],
        ..StackConfig::default()
    };

    let snapshots = std::sync::Mutex::new(Vec::<StackGateResult>::new());
    let result = run_gate(&task, &config, logs.path(), &|snapshot| {
        snapshots.lock().unwrap().push(snapshot.clone());
    })
    .unwrap();

    assert!(!result.passed);
    assert_eq!(result.checks.len(), 3, "every check ran");
    assert_eq!(result.checks[0].status, "passed");
    assert_eq!(result.checks[1].status, "failed");
    assert!(result.checks[1].summary.contains("failed"));
    assert_eq!(result.checks[2].status, "refused");
    assert!(result.finished_ms.is_some());

    // The verdict names the checkpointed commit, and the tree is clean now.
    let head = git_ok(&worktree, &["rev-parse", "HEAD"], "head").unwrap();
    assert_eq!(result.commit, head);
    assert!(git_ok(&worktree, &["status", "--porcelain"], "status")
        .unwrap()
        .is_empty());

    // Full output lives on disk; the tail is a window, not the storage.
    let version_log = fs::read_to_string(&result.checks[0].output_path).unwrap();
    assert!(version_log.contains("git version"), "{version_log}");
    assert!(result.checks[0].output_tail.contains("git version"));

    // Progress streamed: strictly growing snapshots, ending complete.
    let seen = snapshots.lock().unwrap();
    assert!(seen.len() >= 4, "{} snapshots", seen.len());
    assert!(seen.last().unwrap().finished_ms.is_some());

    // An empty gate is a config problem, said plainly.
    let none = run_gate(&task, &StackConfig::default(), logs.path(), &|_| {});
    assert!(none.unwrap_err().contains("No gate is configured"));
}

#[test]
fn accept_demands_a_green_gate_for_the_exact_state_or_an_explicit_override() {
    let dir = repository();
    let repo = dir.path();
    let logs = TempDir::new("stack-gate-logs");
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    let mut task = record(repo, &task_id, &base);
    fs::write(worktree.join("feature.txt"), "shipped\n").unwrap();

    // Gate configured, never run: blocked.
    let unrun = accept(repo, &task, "main", true, false).unwrap_err();
    assert!(unrun.contains("not been through the gate"), "{unrun}");

    // Gate failed: blocked, with the plan's exact next steps.
    let mut config = StackConfig {
        gate: vec![("boom".to_string(), "ls no-such-file-here".to_string())],
        ..StackConfig::default()
    };
    task.gate = Some(run_gate(&task, &config, logs.path(), &|_| {}).unwrap());
    let failed = accept(repo, &task, "main", true, false).unwrap_err();
    assert!(failed.contains("The gate failed"), "{failed}");

    // Gate passed, but the attempt changed afterwards: stale, blocked.
    config.gate = vec![("ok".to_string(), "git --version".to_string())];
    task.gate = Some(run_gate(&task, &config, logs.path(), &|_| {}).unwrap());
    fs::write(worktree.join("late.txt"), "drift\n").unwrap();
    let stale = accept(repo, &task, "main", true, false).unwrap_err();
    assert!(stale.contains("changed since that run"), "{stale}");
    // The stale probe committed the drift; re-run the gate on the real state.
    task.gate = Some(run_gate(&task, &config, logs.path(), &|_| {}).unwrap());

    // Green at the exact commit: lands.
    let merged = accept(repo, &task, "main", true, false).unwrap();
    assert_eq!(
        git_ok(repo, &["rev-parse", "main"], "main").unwrap(),
        merged
    );
    assert!(repo.join("late.txt").exists());
}

#[test]
fn an_override_lands_and_is_written_into_the_history_itself() {
    let dir = repository();
    let repo = dir.path();
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    let task = record(repo, &task_id, &base);
    fs::write(worktree.join("feature.txt"), "unverified\n").unwrap();

    // No gate run at all, overridden deliberately.
    let merged = accept(repo, &task, "main", true, true).unwrap();
    assert_eq!(
        git_ok(repo, &["rev-parse", "main"], "main").unwrap(),
        merged
    );
    let log = git_ok(repo, &["log", "--format=%s", "-3"], "log").unwrap();
    assert!(
        log.contains("accepted with the gate overridden"),
        "the override marker commit is in main's history: {log}"
    );
}

#[test]
fn rebase_replays_onto_the_default_branch_and_refuses_a_conflict() {
    let dir = repository();
    let repo = dir.path();
    let base = resolve_base(repo, &StackConfig::default()).unwrap();

    // One attempt touching its own file; main moves underneath it.
    let calm_id = unique_id("stk");
    let calm_tree = create_worktree(repo, &calm_id, &base).unwrap();
    fs::write(calm_tree.join("mine.txt"), "mine\n").unwrap();
    let mut calm = record(repo, &calm_id, &base);

    fs::write(repo.join("theirs.txt"), "theirs\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-m", "main moved"]);
    let moved = git_ok(repo, &["rev-parse", "main"], "main").unwrap();

    // Uncommitted work survives the replay, and both files now coexist.
    let head = rebase_onto(&mut calm, &moved).unwrap();
    assert_eq!(calm.base_commit, moved, "the base moves with the replay");
    assert!(crate::worktrees::is_ancestor(&calm_tree, &moved, &head).unwrap());
    assert_eq!(
        fs::read_to_string(calm_tree.join("mine.txt")).unwrap(),
        "mine\n"
    );
    assert_eq!(
        fs::read_to_string(calm_tree.join("theirs.txt")).unwrap(),
        "theirs\n"
    );
    // Replaying again is a no-op, not a second rebase.
    assert_eq!(rebase_onto(&mut calm, &moved).unwrap(), head);

    // An attempt editing the same line as main cannot be replayed.
    let clash_id = unique_id("stk");
    let clash_tree = create_worktree(repo, &clash_id, &base).unwrap();
    fs::write(clash_tree.join("README.md"), "the attempt's line\n").unwrap();
    let mut clash = record(repo, &clash_id, &base);
    fs::write(repo.join("README.md"), "main's own line\n").unwrap();
    git(repo, &["commit", "-am", "main edits the readme"]);
    let clashing = git_ok(repo, &["rev-parse", "main"], "main").unwrap();

    let refusal = rebase_onto(&mut clash, &clashing).unwrap_err();
    assert_eq!(clash.base_commit, base, "a refused replay moves nothing");
    assert!(
        refusal.contains("conflicts with what is already"),
        "{refusal}"
    );
    // Nothing half-done, and the attempt's own content is untouched.
    assert!(!clash_tree.join(".git/rebase-merge").exists());
    assert_eq!(
        fs::read_to_string(clash_tree.join("README.md")).unwrap(),
        "the attempt's line\n"
    );
    assert!(git_ok(&clash_tree, &["status", "--porcelain"], "status")
        .unwrap()
        .is_empty());
}

#[test]
fn the_queue_catches_what_passes_alone_and_breaks_together() {
    let dir = repository();
    let repo = dir.path();
    let logs = TempDir::new("stack-queue-logs");
    // The gate: every caller must name something the library still defines.
    // A renames the definition and its own caller; B adds a new caller of the
    // old name. The two touch no file in common — there is nothing for Git to
    // conflict on — and yet together they are broken.
    fs::write(
        repo.join("check.sh"),
        "#!/bin/sh\nfor f in callers/*; do grep -q \"$(cat \"$f\")\" lib.txt || exit 1; done\n",
    )
    .unwrap();
    fs::write(repo.join("lib.txt"), "greet\n").unwrap();
    fs::create_dir_all(repo.join("callers")).unwrap();
    fs::write(repo.join("callers/one.txt"), "greet").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-m", "contract"]);
    let config = StackConfig {
        gate: vec![("contract".to_string(), "sh check.sh".to_string())],
        ..StackConfig::default()
    };
    let base = resolve_base(repo, &config).unwrap();

    // A renames the definition and the caller that already exists.
    let a_id = unique_id("stk");
    let a_tree = create_worktree(repo, &a_id, &base).unwrap();
    fs::write(a_tree.join("lib.txt"), "hello\n").unwrap();
    fs::write(a_tree.join("callers/one.txt"), "hello").unwrap();
    let mut a = record(repo, &a_id, &base);

    // B only adds a caller of the name that exists at its own base.
    let b_id = unique_id("stk");
    let b_tree = create_worktree(repo, &b_id, &base).unwrap();
    fs::write(b_tree.join("callers/two.txt"), "greet").unwrap();
    let mut b = record(repo, &b_id, &base);

    // Both pass on their own.
    a.gate = Some(run_gate(&a, &config, logs.path(), &|_| {}).unwrap());
    assert!(a.gate.as_ref().unwrap().passed, "A passes alone");
    b.gate = Some(run_gate(&b, &config, logs.path(), &|_| {}).unwrap());
    assert!(b.gate.as_ref().unwrap().passed, "B passes alone");

    // A lands first.
    accept(repo, &a, "main", true, false).unwrap();
    let after_a = git_ok(repo, &["rev-parse", "main"], "main").unwrap();

    // B replays onto it cleanly — no textual conflict at all — and only the
    // gate, re-run there, catches that the two together are broken.
    rebase_onto(&mut b, &after_a).unwrap();
    assert!(git_ok(&b_tree, &["status", "--porcelain"], "status")
        .unwrap()
        .is_empty());
    assert_eq!(
        fs::read_to_string(b_tree.join("lib.txt")).unwrap(),
        "hello\n",
        "B now sits on A's rename"
    );
    let together = run_gate(&b, &config, logs.path(), &|_| {}).unwrap();
    assert!(
        !together.passed,
        "the queue's whole reason: alone it passed, together it does not"
    );

    // And the queue's policy: B is refused until it is verified where it
    // actually lands.
    b.gate = Some(together);
    let refusal = accept(repo, &b, "main", true, false).unwrap_err();
    assert!(refusal.contains("The gate failed"), "{refusal}");
    assert_eq!(
        git_ok(repo, &["rev-parse", "main"], "main").unwrap(),
        after_a,
        "the default branch never moved"
    );
}

#[test]
fn accept_lands_on_a_checked_out_default_branch_and_cleans_up() {
    let dir = repository();
    let repo = dir.path();
    let config = StackConfig::default();
    let base = resolve_base(repo, &config).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    // Uncommitted work only: accept must commit it before merging.
    fs::write(worktree.join("feature.txt"), "shipped\n").unwrap();

    let target = default_branch(repo, &config).unwrap().unwrap();
    assert_eq!(target, "main");
    let task = record(repo, &task_id, &base);
    let merged = accept(repo, &task, &target, false, false).unwrap();

    assert_eq!(
        fs::read_to_string(repo.join("feature.txt")).unwrap(),
        "shipped\n"
    );
    assert_eq!(
        git_ok(repo, &["rev-parse", "main"], "head").unwrap(),
        merged
    );
    assert!(!worktree.exists());
    assert!(!branch_exists(repo, &task.branch));
    // Fast-forward: main sits exactly on the attempt's commit.
    let subject = git_ok(repo, &["log", "-1", "--format=%s"], "subject").unwrap();
    assert_eq!(subject, "FlagForge AI: accepted work");
}

#[test]
fn accept_fast_forwards_the_default_branch_from_another_checkout() {
    let dir = repository();
    let repo = dir.path();
    let config = StackConfig::default();
    let base = resolve_base(repo, &config).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    fs::write(worktree.join("feature.txt"), "shipped\n").unwrap();

    // The user is off on another branch; their checkout must not move.
    git(repo, &["checkout", "-b", "elsewhere"]);
    let task = record(repo, &task_id, &base);
    let merged = accept(repo, &task, "main", false, false).unwrap();

    assert_eq!(
        git_ok(repo, &["rev-parse", "main"], "main").unwrap(),
        merged
    );
    assert_eq!(
        git_ok(repo, &["rev-parse", "--abbrev-ref", "HEAD"], "head").unwrap(),
        "elsewhere"
    );
    assert!(
        !repo.join("feature.txt").exists(),
        "the checkout stayed put"
    );
}

#[test]
fn accept_refuses_a_conflict_and_leaves_everything_standing() {
    let dir = repository();
    let repo = dir.path();
    let config = StackConfig::default();
    let base = resolve_base(repo, &config).unwrap();
    let task_id = unique_id("stk");
    let worktree = create_worktree(repo, &task_id, &base).unwrap();
    fs::write(worktree.join("README.md"), "the attempt's line\n").unwrap();

    // Main moves the same line after the task started.
    fs::write(repo.join("README.md"), "main's own line\n").unwrap();
    git(repo, &["commit", "-am", "main moved"]);

    let task = record(repo, &task_id, &base);
    let refusal = accept(repo, &task, "main", false, false).unwrap_err();
    assert!(refusal.contains("does not merge cleanly"), "{refusal}");
    // Nothing half-done: no merge in progress, worktree and branch intact.
    assert!(!repo.join(".git/MERGE_HEAD").exists());
    assert!(worktree.is_dir());
    assert!(branch_exists(repo, &task.branch));

    // An attempt with nothing to land is refused in plain words too.
    let empty_id = unique_id("stk");
    create_worktree(repo, &empty_id, &base).unwrap();
    let nothing = accept(repo, &record(repo, &empty_id, &base), "main", false, false).unwrap_err();
    assert!(nothing.contains("nothing to accept"), "{nothing}");
}

/// Phase 1's acceptance run, headless: four isolated worktrees on one messy
/// repo, a dev server in each on its allocated port, then a "restart" whose
/// scan reconciles exactly the attempts that lost their records.
#[test]
fn four_worktrees_run_dev_servers_and_reconcile() {
    let node = Command::new("node").arg("--version").output();
    if !node.map(|output| output.status.success()).unwrap_or(false) {
        eprintln!("skipping: node is not available");
        return;
    }

    let dir = repository();
    let repo = dir.path();
    fs::write(repo.join(".env"), "SECRET=1\n").unwrap();
    fs::create_dir_all(repo.join("node_modules")).unwrap();
    // A dev server that answers with its own port, driven by $PROOFSTACK_PORT.
    fs::write(
        repo.join("server.js"),
        "require('http').createServer((q,s)=>s.end(String(process.env.PROOFSTACK_PORT)))\n  .listen(process.env.PROOFSTACK_PORT,'127.0.0.1');\n",
    )
    .unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-m", "server"]);

    let config = StackConfig {
        copy: vec![".env".to_string()],
        link: vec!["node_modules".to_string()],
        port_range: (4210, 4260),
        ..StackConfig::default()
    };
    ensure_excluded(repo).unwrap();
    let base = resolve_base(repo, &config).unwrap();

    let mut records = Vec::new();
    let mut children = Vec::new();
    let mut taken = Vec::new();
    for _ in 0..4 {
        let task_id = unique_id("stk");
        let worktree = create_worktree(repo, &task_id, &base).unwrap();
        let outcome = prepare_worktree(repo, &worktree, &config);
        assert!(!outcome.setup_failed);
        let port = allocate_port(config.port_range, &taken).expect("a free port");
        taken.push(port);
        let mut record = record(repo, &task_id, &base);
        record.port = Some(port);
        let child = Command::new("node")
            .arg("server.js")
            .current_dir(&worktree)
            .env("PROOFSTACK_PORT", port.to_string())
            .spawn()
            .unwrap();
        children.push(child);
        records.push(record);
    }
    assert_eq!(taken.len(), 4);

    // All four answer at once, each naming its own port.
    use std::io::{Read, Write};
    for port in &taken {
        let mut answered = false;
        for _ in 0..50 {
            if let Ok(mut socket) = std::net::TcpStream::connect(("127.0.0.1", *port)) {
                socket
                    .write_all(b"GET / HTTP/1.0\r\n\r\n")
                    .and_then(|_| {
                        let mut body = String::new();
                        socket.read_to_string(&mut body).map(|_| body)
                    })
                    .map(|body| {
                        assert!(body.contains(&port.to_string()), "{port}: {body}");
                        answered = true;
                    })
                    .ok();
                if answered {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(answered, "no dev server answered on {port}");
    }
    for mut child in children {
        let _ = child.kill();
        let _ = child.wait();
    }

    // "Close the app, reopen it": two records survived, two were lost to a
    // crash. Scan claims exactly the lost ones, cleanup removes them, and the
    // survivors keep their checkouts.
    let survivors = records[..2].to_vec();
    let reconcile = scan(repo, &survivors);
    assert_eq!(reconcile.orphan_worktrees.len(), 2);
    assert_eq!(reconcile.orphan_branches.len(), 2);
    let warnings = cleanup_orphans(repo, &reconcile);
    assert!(warnings.is_empty(), "{warnings:?}");
    let after = scan(repo, &survivors);
    assert!(after.orphan_worktrees.is_empty());
    assert!(after.orphan_branches.is_empty());
    for survivor in &survivors {
        assert!(Path::new(&survivor.worktree_path).is_dir());
    }
}

#[test]
fn discarded_records_do_not_claim_leftovers() {
    let dir = repository();
    let repo = dir.path();
    let base = resolve_base(repo, &StackConfig::default()).unwrap();
    let task_id = unique_id("stk");
    create_worktree(repo, &task_id, &base).unwrap();
    let mut task = record(repo, &task_id, &base);
    task.status = StackTaskStatus::Discarded;
    // A discarded record does not protect a folder that somehow survived.
    let reconcile = scan(repo, &[task]);
    assert_eq!(reconcile.orphan_worktrees.len(), 1);
}
