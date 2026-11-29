//! What verification promises, checked.
//!
//! The promise these all serve: an agent's claim is never evidence, and a
//! command FlagForge AI did not detect in the project is never run.

use super::*;
use crate::context::ProjectContext;
use crate::git::GitContext;
use crate::testutil::TempDir;

/* --- fixtures --- */

fn context(kind: &str) -> ProjectContext {
    let (important, build, test, frameworks) = match kind {
        "android" => (
            vec!["build.gradle".to_string()],
            vec!["./gradlew build".to_string()],
            vec!["./gradlew test".to_string()],
            vec!["Android".to_string()],
        ),
        "node" => (
            vec!["package.json".to_string()],
            vec!["npm run build".to_string()],
            vec!["npm test".to_string()],
            vec!["React".to_string()],
        ),
        "tauri" => (
            vec!["package.json".to_string(), "tauri.conf.json".to_string()],
            vec!["npm run build".to_string()],
            vec!["npm test".to_string()],
            vec!["Tauri".to_string()],
        ),
        "rust" => (
            vec!["Cargo.toml".to_string()],
            vec!["cargo build".to_string()],
            vec!["cargo test".to_string()],
            Vec::new(),
        ),
        _ => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
    };

    ProjectContext {
        project_path: "/projects/demo".to_string(),
        project_name: "demo".to_string(),
        languages: Vec::new(),
        frameworks,
        git: GitContext {
            is_repository: true,
            ..GitContext::default()
        },
        important_files: important,
        limited_file_tree: Vec::new(),
        tree_truncated: false,
        likely_build_commands: build,
        likely_test_commands: test,
        relevant_files: Vec::new(),
        context_warnings: Vec::new(),
        total_entries_scanned: 0,
        is_large_project: false,
        relevance_confidence_low: false,
        total_context_chars: 0,
        context_limit_reached: false,
        limits: Default::default(),
    }
}

fn result(status: VerificationStatus, kind: VerificationType) -> VerificationResult {
    VerificationResult {
        id: "vrf_1".to_string(),
        manager_request_id: "req_1".to_string(),
        assignment_id: "req_1_t0".to_string(),
        criterion_id: "c1".to_string(),
        verification_type: kind,
        command: "cargo test".to_string(),
        status,
        summary: String::new(),
        evidence_reference: String::new(),
        source: VerificationSource::ProofStack,
        note: None,
        started_at: 1,
        finished_at: Some(2),
    }
}

/* --- the agent's claim --- */

#[test]
fn a_report_is_read_but_never_believed() {
    let output = "\
Working on the settings button.
Files changed:
- app/src/main/java/SettingsScreen.kt
Commands run:
- ./gradlew assembleDebug
Checks passed or failed:
- build passed
Unresolved problems:
- none
Evidence collected:
- gradle output above
";

    let report = parse_completion_report("req_1", "req_1_t0", 1, output, false);

    assert_eq!(report.status, ReportStatus::Claimed);
    assert_eq!(
        report.files_changed,
        vec!["app/src/main/java/SettingsScreen.kt".to_string()]
    );
    assert_eq!(
        report.commands_run,
        vec!["./gradlew assembleDebug".to_string()]
    );
    assert_eq!(report.checks_reported, vec!["build passed".to_string()]);
    assert_eq!(
        report.claimed_evidence,
        vec!["gradle output above".to_string()]
    );
    // The whole point: a claim of success is not a verdict of success.
    assert_eq!(verdict(&[]), CompletionVerdict::NotStarted);
}

#[test]
fn an_agent_saying_done_is_not_a_report() {
    let report = parse_completion_report("req_1", "req_1_t0", 1, "Done!\n", false);
    assert_eq!(report.status, ReportStatus::NotProvided);
    assert!(report.files_changed.is_empty());
}

#[test]
fn headings_with_nothing_under_them_are_malformed() {
    let output = "Files changed:\n\nCommands run:\n";
    let report = parse_completion_report("req_1", "req_1_t0", 1, output, false);
    assert_eq!(report.status, ReportStatus::Malformed);
}

#[test]
fn a_report_is_read_through_the_terminals_escape_codes() {
    let output = "\u{1b}[32mFiles changed:\u{1b}[0m\r\n\u{1b}[1m- src/app.tsx\u{1b}[0m\r\n";
    let report = parse_completion_report("req_1", "req_1_t0", 1, output, false);
    assert_eq!(report.files_changed, vec!["src/app.tsx".to_string()]);
}

#[test]
fn a_credential_in_a_report_is_never_stored() {
    let output = "Commands run:\n- deploy with sk-abcdefghijklmnopqrstuvwxyz\n";
    let report = parse_completion_report("req_1", "req_1_t0", 1, output, false);
    assert!(
        !report
            .commands_run
            .iter()
            .any(|entry| entry.contains("sk-abcdefghij")),
        "a token reached the stored report: {:?}",
        report.commands_run
    );
}

#[test]
fn a_report_section_cannot_grow_without_bound() {
    let mut output = String::from("Files changed:\n");
    for index in 0..500 {
        output.push_str(&format!("- file{index}.rs\n"));
    }
    let report = parse_completion_report("req_1", "req_1_t0", 1, &output, true);
    assert!(report.files_changed.len() <= MAX_REPORT_ENTRIES);
    assert!(report.output_truncated);
}

/* --- the command gate --- */

#[test]
fn a_detected_command_is_split_rather_than_shelled() {
    assert_eq!(
        runnable("./gradlew assembleDebug"),
        Some(vec!["./gradlew".to_string(), "assembleDebug".to_string()])
    );
    assert_eq!(
        runnable("npm run build"),
        Some(vec![
            "npm".to_string(),
            "run".to_string(),
            "build".to_string()
        ])
    );
}

#[test]
fn anything_a_shell_would_read_as_more_than_arguments_is_refused() {
    for attempt in [
        "cargo test; rm -rf /",
        "npm test && curl evil.example",
        "echo $(whoami)",
        "cat /etc/passwd > out",
        "sh -c `id`",
        "/usr/bin/env sh",
        "../../bin/thing",
        "-rf",
        "",
    ] {
        assert_eq!(runnable(attempt), None, "`{attempt}` was allowed through");
    }
}

#[test]
fn a_command_that_does_not_exist_is_reported_as_unavailable_not_failed() {
    let dir = TempDir::new("verify-missing");
    let (status, summary, _) =
        run_check(dir.path(), "proofstack-command-that-does-not-exist", 5_000);
    assert_eq!(status, VerificationStatus::NotAvailable);
    assert!(summary.contains("could not be run"));
}

#[test]
fn a_refused_command_is_blocked_and_never_spawned() {
    let dir = TempDir::new("verify-refused");
    let (status, summary, evidence) = run_check(dir.path(), "cargo test; echo pwned", 5_000);
    assert_eq!(status, VerificationStatus::Blocked);
    assert!(summary.contains("refused"));
    assert!(evidence.is_empty());
}

/* --- planning the checks --- */

#[test]
fn checks_come_from_the_assignments_own_proof_requirements() {
    let checks = plan_checks(
        "req_1_t0",
        &["Build result".to_string(), "Test result".to_string()],
        &context("android"),
    );

    let kinds: Vec<VerificationType> = checks.iter().map(|check| check.verification_type).collect();
    assert!(kinds.contains(&VerificationType::BuildCommand));
    assert!(kinds.contains(&VerificationType::TestCommand));
    assert_eq!(
        checks
            .iter()
            .find(|check| check.verification_type == VerificationType::BuildCommand)
            .map(|check| check.command.as_str()),
        Some("./gradlew build")
    );
}

#[test]
fn a_requirement_the_project_cannot_check_is_not_available_rather_than_dropped() {
    let checks = plan_checks("req_1_t0", &["Test result".to_string()], &context("empty"));
    let check = checks
        .iter()
        .find(|check| check.verification_type == VerificationType::TestCommand)
        .expect("the test check survived");
    assert!(check.command.is_empty());

    let row = pending_result("req_1", "req_1_t0", check, 0);
    assert_eq!(row.status, VerificationStatus::NotAvailable);
    assert_ne!(verdict(&[row]), CompletionVerdict::Completed);
}

#[test]
fn a_manual_criterion_asks_a_person_rather_than_passing_itself() {
    let checks = plan_checks(
        "req_1_t0",
        &["Manual inspection of the rounded corner".to_string()],
        &context("android"),
    );
    let check = &checks[0];
    assert_eq!(check.verification_type, VerificationType::ManualCheck);

    let row = pending_result("req_1", "req_1_t0", check, 0);
    assert_eq!(row.status, VerificationStatus::RequiresUserCheck);
    assert_eq!(verdict(&[row]), CompletionVerdict::AwaitingUserConfirmation);
}

#[test]
fn a_repository_always_gets_a_diff_review() {
    let checks = plan_checks("req_1_t0", &[], &context("rust"));
    assert!(checks
        .iter()
        .any(|check| check.verification_type == VerificationType::DiffInspection));
}

/* --- the verdict --- */

#[test]
fn a_failed_build_blocks_completion() {
    let results = vec![
        result(VerificationStatus::Passed, VerificationType::TestCommand),
        result(VerificationStatus::Failed, VerificationType::BuildCommand),
    ];
    assert_eq!(verdict(&results), CompletionVerdict::VerificationFailed);
    assert!(verdict(&results).message().contains("verification failed"));
}

#[test]
fn a_failed_test_blocks_completion() {
    let results = vec![result(
        VerificationStatus::Failed,
        VerificationType::TestCommand,
    )];
    assert_eq!(verdict(&results), CompletionVerdict::VerificationFailed);
}

#[test]
fn every_check_passing_is_the_only_route_to_completed() {
    let results = vec![
        result(VerificationStatus::Passed, VerificationType::BuildCommand),
        result(VerificationStatus::Passed, VerificationType::TestCommand),
        result(VerificationStatus::Passed, VerificationType::DiffInspection),
    ];
    assert_eq!(verdict(&results), CompletionVerdict::Completed);
    assert_eq!(verdict(&results).message(), "Task completed and verified.");
}

#[test]
fn an_unfinished_check_is_never_completed() {
    let results = vec![
        result(VerificationStatus::Passed, VerificationType::BuildCommand),
        result(VerificationStatus::Running, VerificationType::TestCommand),
    ];
    assert_eq!(verdict(&results), CompletionVerdict::VerificationRunning);
    assert!(!verification_settled(&results));
}

#[test]
fn nothing_checked_is_unverified_rather_than_complete() {
    assert_eq!(verdict(&[]), CompletionVerdict::NotStarted);
    assert!(!verification_settled(&[]));
    assert_eq!(
        CompletionVerdict::Unverified.message(),
        "Agent ended before the assignment was verified."
    );
}

#[test]
fn verification_finishing_is_what_unblocks_a_dependent_not_passing() {
    let failed = vec![result(
        VerificationStatus::Failed,
        VerificationType::BuildCommand,
    )];
    let manual = vec![result(
        VerificationStatus::RequiresUserCheck,
        VerificationType::ManualCheck,
    )];
    assert!(verification_settled(&failed));
    assert!(verification_settled(&manual));
}

/* --- run instructions --- */

#[test]
fn an_android_project_gets_its_gradle_commands() {
    let instructions = run_instructions(&context("android"), &[]);
    assert_eq!(instructions.project_kind, "Android");
    assert!(instructions.confirmed);
    assert!(instructions
        .steps
        .iter()
        .any(|step| step == "./gradlew assembleDebug"));
    assert!(instructions
        .steps
        .iter()
        .any(|step| step.contains("Android Studio")));
}

#[test]
fn a_node_project_gets_its_own_package_scripts() {
    let instructions = run_instructions(&context("node"), &[]);
    assert_eq!(instructions.project_kind, "Node");
    assert!(instructions.steps.iter().any(|step| step == "npm install"));
    assert!(instructions
        .steps
        .iter()
        .any(|step| step == "npm run build"));
}

#[test]
fn a_tauri_project_gets_its_launch_command() {
    let instructions = run_instructions(&context("tauri"), &[]);
    assert_eq!(instructions.project_kind, "Tauri");
    assert!(instructions.steps.iter().any(|step| step == "npm install"));
    assert!(instructions.steps.iter().any(|step| step.contains("tauri")));
}

#[test]
fn a_rust_project_gets_cargo() {
    let instructions = run_instructions(&context("rust"), &[]);
    assert_eq!(instructions.project_kind, "Rust");
    assert!(instructions.steps.iter().any(|step| step == "cargo run"));
    assert!(instructions.steps.iter().any(|step| step == "cargo test"));
}

#[test]
fn an_unknown_project_says_so_rather_than_inventing_a_command() {
    let instructions = run_instructions(&context("empty"), &[]);
    assert!(!instructions.confirmed);
    assert!(instructions.steps.is_empty());
    assert!(instructions.note.contains("could not confirm"));
}

#[test]
fn a_command_a_check_really_ran_is_worth_repeating() {
    let instructions = run_instructions(&context("empty"), &["make demo".to_string()]);
    assert!(instructions.confirmed);
    assert!(instructions.steps.iter().any(|step| step == "make demo"));
}

/* --- really running one ---
 *
 * A check that only ever ran against a mock would prove nothing about the one
 * thing that matters: that a failing build really comes back as failed. These
 * spawn a real process in a real folder.
 */

/// Writes an executable script into `dir` and returns the command for it.
fn script(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    format!("./{name}")
}

#[test]
fn a_check_that_really_passes_is_reported_as_passed_with_its_output() {
    let dir = TempDir::new("verify-pass");
    let command = script(dir.path(), "ok.sh", "echo 'build ok'");

    let (status, summary, evidence) = run_check(dir.path(), &command, 30_000);

    assert_eq!(status, VerificationStatus::Passed);
    assert!(summary.contains("passed"));
    assert!(
        evidence.contains("build ok"),
        "the real output was not kept"
    );
}

#[test]
fn a_check_that_really_fails_reports_the_exit_code_and_blocks_completion() {
    let dir = TempDir::new("verify-fail");
    let command = script(
        dir.path(),
        "bad.sh",
        "echo 'build failed: no borderRadius' >&2\nexit 2",
    );

    let (status, summary, evidence) = run_check(dir.path(), &command, 30_000);

    assert_eq!(status, VerificationStatus::Failed);
    assert!(summary.contains("exit code 2"), "{summary}");
    assert!(evidence.contains("no borderRadius"));

    // And a real failure is what stops the work being called complete.
    let mut row = result(status, VerificationType::BuildCommand);
    row.summary = summary;
    assert_eq!(verdict(&[row]), CompletionVerdict::VerificationFailed);
}

#[test]
fn a_check_that_never_finishes_is_stopped_rather_than_waited_on_forever() {
    let dir = TempDir::new("verify-hang");
    let command = script(dir.path(), "hang.sh", "sleep 60");

    let started = std::time::Instant::now();
    let (status, summary, _) = run_check(dir.path(), &command, 1_500);

    assert_eq!(status, VerificationStatus::Failed);
    assert!(summary.contains("did not finish"));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "the check was not bounded"
    );
}

#[test]
fn a_credential_a_check_printed_is_never_kept_as_evidence() {
    let dir = TempDir::new("verify-secret");
    let command = script(
        dir.path(),
        "leak.sh",
        "echo 'TOKEN=sk-abcdefghijklmnopqrst'",
    );

    let (_, _, evidence) = run_check(dir.path(), &command, 30_000);

    assert!(
        !evidence.contains("sk-abcdefghijklmnopqrst"),
        "a token reached stored evidence: {evidence}"
    );
}

/* --- the whole flow, against a real throwaway project ---
 *
 * Everything above tests a piece. This runs the sequence an approved
 * assignment really goes through once its agent stops: read the project, work
 * out what can be checked, run it, and decide. It builds its own project so it
 * can break it on purpose, and it never touches the FlagForge AI repository.
 */

/// A tiny Node project with a build that fails when the change is undone.
fn demo_project(dir: &Path) {
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"settings-demo","version":"0.1.0","private":true,"scripts":{"build":"node scripts/build.mjs","test":"node --test src/settings.test.mjs"}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("scripts/build.mjs"),
        "import { readFileSync } from 'node:fs';\n\
         const source = readFileSync(new URL('../src/Settings.jsx', import.meta.url), 'utf8');\n\
         if (!/borderRadius/.test(source)) {\n\
         console.error('build failed: the Settings button has no borderRadius');\n\
         process.exit(1);\n\
         }\n\
         console.log('build ok');\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/Settings.jsx"),
        "export function SettingsButton({ onOpen }) {\n\
         return <button aria-label=\"Settings\" onClick={onOpen} style={{ borderRadius: 16 }}>Settings</button>;\n\
         }\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/settings.test.mjs"),
        "import { test } from 'node:test';\n\
         import assert from 'node:assert/strict';\n\
         import { readFileSync } from 'node:fs';\n\
         test('the settings button keeps its label', () => {\n\
         const source = readFileSync(new URL('./Settings.jsx', import.meta.url), 'utf8');\n\
         assert.match(source, /aria-label=\"Settings\"/);\n\
         });\n",
    )
    .unwrap();
}

/// Whether `npm` can actually be run here. Without it the assertions would be
/// about this machine rather than about FlagForge AI.
fn npm_available() -> bool {
    Command::new("npm")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn a_real_project_is_checked_with_its_own_commands_and_passes() {
    if !npm_available() {
        eprintln!("skipping: npm is not runnable here");
        return;
    }
    let dir = TempDir::new("verify-demo-pass");
    demo_project(dir.path());

    // The commands come from the project itself, not from anything the agent
    // or the renderer said.
    let project = crate::context::build(
        dir.path(),
        "Make the Settings button more rounded.",
        &Default::default(),
    );
    assert!(
        project
            .likely_build_commands
            .contains(&"npm run build".to_string()),
        "detection did not find the project's own build script"
    );

    let checks = plan_checks(
        "req_1_t0",
        &["Build result".to_string(), "Test result".to_string()],
        &project,
    );
    let mut results = Vec::new();
    for (index, check) in checks.iter().enumerate() {
        let mut row = pending_result("req_1", "req_1_t0", check, index);
        if row.status == VerificationStatus::Running {
            let (status, summary, evidence) = run_check(dir.path(), &row.command, 120_000);
            row.status = status;
            row.summary = summary;
            row.evidence_reference = evidence;
        }
        results.push(row);
    }

    let build = results
        .iter()
        .find(|row| row.verification_type == VerificationType::BuildCommand)
        .expect("a build check");
    assert_eq!(
        build.status,
        VerificationStatus::Passed,
        "{}",
        build.summary
    );
    assert!(build.evidence_reference.contains("build ok"));

    // Not a git repository, so the diff check is not available — and that alone
    // keeps the work out of "completed", which is the honest answer.
    assert_ne!(verdict(&results), CompletionVerdict::VerificationFailed);

    // The run instructions come from the same real project.
    let instructions = run_instructions(&project, &["npm run build".to_string()]);
    assert_eq!(instructions.project_kind, "Node");
    assert!(instructions.confirmed);
    assert!(instructions.steps.iter().any(|step| step == "npm install"));
    assert!(instructions
        .steps
        .iter()
        .any(|step| step == "npm run build"));
}

#[test]
fn a_real_project_whose_build_breaks_is_never_called_completed() {
    if !npm_available() {
        eprintln!("skipping: npm is not runnable here");
        return;
    }
    let dir = TempDir::new("verify-demo-fail");
    demo_project(dir.path());

    // What a bad agent leaves behind: the change reverted, and a confident
    // completion report claiming otherwise.
    std::fs::write(
        dir.path().join("src/Settings.jsx"),
        "export function SettingsButton() { return <button>Settings</button>; }\n",
    )
    .unwrap();
    let claim = parse_completion_report(
        "req_1",
        "req_1_t0",
        1,
        "Files changed:\n- src/Settings.jsx\nChecks passed or failed:\n- build passed\n",
        false,
    );
    assert_eq!(claim.status, ReportStatus::Claimed);

    let project = crate::context::build(
        dir.path(),
        "Make the Settings button more rounded.",
        &Default::default(),
    );
    let checks = plan_checks("req_1_t0", &["Build result".to_string()], &project);
    let mut row = pending_result(
        "req_1",
        "req_1_t0",
        checks
            .iter()
            .find(|check| check.verification_type == VerificationType::BuildCommand)
            .expect("a build check"),
        0,
    );
    let (status, summary, evidence) = run_check(dir.path(), &row.command, 120_000);
    row.status = status;
    row.summary = summary;
    row.evidence_reference = evidence;

    assert_eq!(row.status, VerificationStatus::Failed);
    assert!(row.evidence_reference.contains("no borderRadius"));
    // The agent said it passed. The build says otherwise, and the build wins.
    assert_eq!(verdict(&[row]), CompletionVerdict::VerificationFailed);
}

/* --- a criterion only a person can judge --- */

#[test]
fn an_empty_diff_is_a_failed_change_not_a_passed_check() {
    // `git diff --stat` exits 0 whether or not anything changed, so an agent
    // that did nothing at all came back "passed" — the most misleading result
    // verification could produce.
    let (status, summary) = interpret(
        VerificationType::DiffInspection,
        VerificationStatus::Passed,
        "   \n",
    );
    assert_eq!(status, VerificationStatus::Failed);
    assert!(summary.unwrap().contains("Nothing in the project changed"));

    // A real diff is left exactly as the command reported it.
    let (status, summary) = interpret(
        VerificationType::DiffInspection,
        VerificationStatus::Passed,
        " src/greeting.js | 2 +-\n",
    );
    assert_eq!(status, VerificationStatus::Passed);
    assert_eq!(summary, None);

    // And no other kind of check is second-guessed.
    let (status, summary) = interpret(
        VerificationType::TestCommand,
        VerificationStatus::Passed,
        "",
    );
    assert_eq!(status, VerificationStatus::Passed);
    assert_eq!(summary, None);
}

#[test]
fn a_confirmed_manual_criterion_satisfies_only_itself() {
    let mut looked_at = result(
        VerificationStatus::RequiresUserCheck,
        VerificationType::ManualCheck,
    );
    looked_at.criterion_id = "c_visual".to_string();
    let mut also_manual = result(
        VerificationStatus::RequiresUserCheck,
        VerificationType::ManualCheck,
    );
    also_manual.criterion_id = "c_other".to_string();
    also_manual.id = "vrf_2".to_string();

    // Two manual criteria, one confirmed. The other is untouched, so the work
    // is still not complete — one confirmation must never approve the rest.
    looked_at.status = VerificationStatus::Passed;
    looked_at.source = VerificationSource::User;
    let results = vec![looked_at.clone(), also_manual.clone()];
    assert_eq!(
        verdict(&results),
        CompletionVerdict::AwaitingUserConfirmation
    );

    // Both confirmed: now it may complete.
    also_manual.status = VerificationStatus::Passed;
    also_manual.source = VerificationSource::User;
    assert_eq!(
        verdict(&[looked_at.clone(), also_manual.clone()]),
        CompletionVerdict::Completed
    );
}

#[test]
fn a_rejected_manual_criterion_blocks_completion() {
    let mut rejected = result(VerificationStatus::Failed, VerificationType::ManualCheck);
    rejected.source = VerificationSource::User;
    rejected.note = Some("The greeting still has no exclamation mark.".to_string());

    // A person's "no" carries exactly as much weight as a failing build.
    assert_eq!(
        verdict(&[
            result(VerificationStatus::Passed, VerificationType::TestCommand),
            rejected,
        ]),
        CompletionVerdict::VerificationFailed
    );
}

#[test]
fn a_check_proofstack_ran_is_recorded_as_its_own_not_as_a_confirmation() {
    let check = plan_checks("t0", &["Test result".to_string()], &context("node"));
    let row = pending_result("req_1", "t0", &check[0], 0);
    assert_eq!(row.source, VerificationSource::ProofStack);
    assert_eq!(row.note, None);
}

#[test]
fn the_run_instructions_include_the_way_to_start_it_and_the_way_to_check_it() {
    // A Node project with both a start script and a test script: the old
    // instructions could only ever offer `npm run build`.
    let mut project = context("node");
    project.likely_build_commands = vec!["npm start".to_string(), "npm run build".to_string()];
    project.likely_test_commands = vec!["npm test".to_string()];

    let instructions = run_instructions(&project, &[]);
    assert!(instructions.confirmed);
    assert!(instructions.steps.iter().any(|step| step == "npm install"));
    assert!(
        instructions.steps.iter().any(|step| step == "npm start"),
        "no way to run it: {:?}",
        instructions.steps
    );
    assert!(
        instructions.steps.iter().any(|step| step == "npm test"),
        "no way to check it: {:?}",
        instructions.steps
    );
}

#[test]
fn a_confirmation_is_only_accepted_for_a_criterion_it_really_owns() {
    let mut waiting = result(
        VerificationStatus::RequiresUserCheck,
        VerificationType::ManualCheck,
    );
    waiting.manager_request_id = "req_1".to_string();

    let ok = ConfirmationContext {
        row: Some(&waiting),
        active_request_id: Some("req_1"),
        workspace_configuration_id: "wsc_1",
        request_workspace_configuration_id: Some("wsc_1"),
        assignment_in_plan: true,
    };
    assert_eq!(confirmation_block(&ok), None);

    // An id the renderer invented.
    assert!(confirmation_block(&ConfirmationContext { row: None, ..ok })
        .unwrap()
        .contains("not a check"));

    // A criterion from another request, or reached through another workspace.
    assert!(confirmation_block(&ConfirmationContext {
        active_request_id: Some("req_other"),
        ..ok
    })
    .unwrap()
    .contains("different request"));
    assert!(confirmation_block(&ConfirmationContext {
        request_workspace_configuration_id: Some("wsc_other"),
        ..ok
    })
    .unwrap()
    .contains("different workspace"));

    // A criterion whose assignment is not in the plan any more.
    assert!(confirmation_block(&ConfirmationContext {
        assignment_in_plan: false,
        ..ok
    })
    .is_some());

    // And nothing at all when no plan is live.
    assert!(confirmation_block(&ConfirmationContext {
        active_request_id: None,
        ..ok
    })
    .is_some());
}

#[test]
fn a_check_proofstack_ran_can_never_be_overruled_from_the_screen() {
    // The property that keeps a button from beating a failing build.
    for status in [
        VerificationStatus::Failed,
        VerificationStatus::Passed,
        VerificationStatus::Running,
        VerificationStatus::NotAvailable,
        VerificationStatus::Blocked,
    ] {
        let mut ran = result(status, VerificationType::TestCommand);
        ran.manager_request_id = "req_1".to_string();
        let blocked = confirmation_block(&ConfirmationContext {
            row: Some(&ran),
            active_request_id: Some("req_1"),
            workspace_configuration_id: "wsc_1",
            request_workspace_configuration_id: Some("wsc_1"),
            assignment_in_plan: true,
        });
        assert!(
            blocked.unwrap().contains("its result stands"),
            "a {status:?} check FlagForge AI ran was answerable from the screen"
        );
    }
}

#[test]
fn the_same_criterion_cannot_be_answered_twice() {
    let mut answered = result(
        VerificationStatus::RequiresUserCheck,
        VerificationType::ManualCheck,
    );
    answered.manager_request_id = "req_1".to_string();
    answered.source = VerificationSource::User;

    assert!(confirmation_block(&ConfirmationContext {
        row: Some(&answered),
        active_request_id: Some("req_1"),
        workspace_configuration_id: "wsc_1",
        request_workspace_configuration_id: Some("wsc_1"),
        assignment_in_plan: true,
    })
    .unwrap()
    .contains("already answered"));
}
