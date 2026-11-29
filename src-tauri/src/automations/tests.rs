use super::*;
use crate::stack::{StackGateCheck, StackGateResult};

fn draft(name: &str) -> AutomationDraft {
    AutomationDraft {
        name: name.to_string(),
        project_id: "prj_1".to_string(),
        prompt: "Review yesterday's changes and fix regressions.".to_string(),
        runtime_id: crate::agents::AGENT_CLAUDE_CODE.to_string(),
        skill_id: None,
        skill_digest: None,
        precheck: None,
        precheck_timeout_ms: None,
        schedule: None,
        grace_ms: None,
        session_mode: None,
        max_retries: None,
        max_runtime_ms: None,
        max_changed_files: None,
    }
}

fn run(id: &str, status: AutomationRunStatus) -> AutomationRunRecord {
    AutomationRunRecord {
        id: id.to_string(),
        automation_id: "auto_1".to_string(),
        project_id: "prj_1".to_string(),
        trigger: "manual".to_string(),
        status,
        attempt: 1,
        max_attempts: 3,
        started_at: 1_000,
        finished_at: Some(61_000),
        worktree_path: "/repo/.proofstack/wt/run".to_string(),
        branch: "agent/run".to_string(),
        base_commit: "abc".to_string(),
        session_id: None,
        gate: None,
        files_changed: None,
        failure_reason: None,
        agent_summary: None,
        cost_usd: None,
        snapshot_commit: None,
        merge_commit: None,
        timeline: Vec::new(),
    }
}

fn gate(passed: bool) -> StackGateResult {
    StackGateResult {
        task_id: "run".to_string(),
        commit: "abc".to_string(),
        started_at: 0,
        finished_ms: Some(10),
        passed,
        checks: vec![StackGateCheck {
            name: "test".to_string(),
            command: "npm test".to_string(),
            status: if passed { "passed" } else { "failed" }.to_string(),
            summary: "`npm test` failed with exit code 1.".to_string(),
            duration_ms: 10,
            output_tail: "2 tests failed: login.spec".to_string(),
            output_path: "/logs/test.log".to_string(),
        }],
    }
}

/* --- validation --- */

#[test]
fn a_draft_becomes_a_record_with_safe_defaults() {
    let record = validate_draft(&draft("Nightly"), "auto_1".to_string(), 42).unwrap();

    assert_eq!(record.max_retries, DEFAULT_RETRIES);
    assert_eq!(record.max_runtime_ms, DEFAULT_MAX_RUNTIME_MS);
    assert_eq!(record.grace_ms, DEFAULT_GRACE_MS);
    assert!(record.enabled);
    assert!(record.permissions.modify_files);
    assert_eq!(record.session_mode, AutomationSessionMode::Fresh);
}

#[test]
fn a_nameless_or_promptless_draft_is_refused() {
    let mut empty_name = draft("   ");
    empty_name.name = "   ".to_string();
    assert!(validate_draft(&empty_name, "a".to_string(), 0).is_err());

    let mut empty_prompt = draft("ok");
    empty_prompt.prompt = " ".to_string();
    assert!(validate_draft(&empty_prompt, "a".to_string(), 0).is_err());
}

#[test]
fn a_pinned_skill_requires_a_complete_hex_digest() {
    let mut incomplete = draft("pinned");
    incomplete.skill_id = Some("skill-review-1234".to_string());
    assert!(validate_draft(&incomplete, "a".to_string(), 0).is_err());

    let mut invalid = draft("pinned");
    invalid.skill_id = Some("skill-review-1234".to_string());
    invalid.skill_digest = Some("z".repeat(64));
    assert!(validate_draft(&invalid, "a".to_string(), 0).is_err());

    let mut valid = draft("pinned");
    valid.skill_id = Some("skill-review-1234".to_string());
    valid.skill_digest = Some("a".repeat(64));
    assert!(validate_draft(&valid, "a".to_string(), 0).is_ok());
}

#[test]
fn only_a_headless_capable_agent_may_automate() {
    let mut terminal = draft("shell");
    terminal.runtime_id = crate::agents::AGENT_TERMINAL.to_string();
    assert!(validate_draft(&terminal, "a".to_string(), 0).is_err());

    let mut codex = draft("codex");
    codex.runtime_id = crate::agents::AGENT_CODEX_CLI.to_string();
    assert!(validate_draft(&codex, "a".to_string(), 0).is_ok());
}

#[test]
fn a_shell_shaped_precheck_is_refused() {
    let mut sneaky = draft("sneaky");
    sneaky.precheck = Some("rm -rf / && echo done".to_string());
    assert!(validate_draft(&sneaky, "a".to_string(), 0).is_err());

    let mut plain = draft("plain");
    plain.precheck = Some("git status".to_string());
    assert!(validate_draft(&plain, "a".to_string(), 0).is_ok());
}

#[test]
fn retries_beyond_the_cap_are_refused() {
    let mut eager = draft("eager");
    eager.max_retries = Some(MAX_RETRIES + 1);
    assert!(validate_draft(&eager, "a".to_string(), 0).is_err());
}

#[test]
fn an_impossible_schedule_is_refused() {
    for schedule in [
        AutomationSchedule {
            days: vec![],
            hour: 24,
            minute: 0,
            interval_minutes: None,
        },
        AutomationSchedule {
            days: vec![],
            hour: 0,
            minute: 60,
            interval_minutes: None,
        },
        AutomationSchedule {
            days: vec![7],
            hour: 9,
            minute: 0,
            interval_minutes: None,
        },
        AutomationSchedule {
            days: vec![],
            hour: 9,
            minute: 0,
            interval_minutes: Some(1),
        },
    ] {
        let mut bad = draft("bad");
        bad.schedule = Some(schedule);
        assert!(validate_draft(&bad, "a".to_string(), 0).is_err());
    }
}

/* --- serialization --- */

#[test]
fn records_round_trip_through_json() {
    let record = validate_draft(&draft("Nightly"), "auto_1".to_string(), 42).unwrap();
    let json = serde_json::to_string(&record).unwrap();
    let parsed: AutomationRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, record);
    assert!(json.contains("projectId"), "fields must be camelCase");

    let mut attempt = run("r1", AutomationRunStatus::AwaitingApproval);
    attempt.gate = Some(gate(true));
    attempt.push_event(1, "started", "The run started.", None);
    let json = serde_json::to_string(&attempt).unwrap();
    let parsed: AutomationRunRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed, attempt);
}

#[test]
fn an_older_record_without_new_fields_still_loads() {
    // The migration contract: absent optional fields become defaults.
    let minimal = r#"{
        "id":"auto_1","projectId":"prj_1","name":"n","prompt":"p",
        "runtimeId":"claude-code","enabled":true,"createdAt":1,"updatedAt":1
    }"#;
    let parsed: AutomationRecord = serde_json::from_str(minimal).unwrap();
    assert_eq!(parsed.max_retries, DEFAULT_RETRIES);
    assert_eq!(parsed.schedule, None);
    assert!(parsed.permissions.run_gate_commands);
}

/* --- schedule arithmetic --- */

#[test]
fn an_interval_schedule_fires_after_its_interval() {
    let schedule = AutomationSchedule {
        days: vec![],
        hour: 0,
        minute: 0,
        interval_minutes: Some(30),
    };
    assert_eq!(
        next_run_at(&schedule, 1_000_000),
        Some(1_000_000 + 30 * 60_000)
    );
}

#[test]
fn a_daily_schedule_lands_on_the_named_local_time_within_a_day() {
    let now = crate::store::now_millis();
    let schedule = AutomationSchedule {
        days: vec![],
        hour: 9,
        minute: 30,
        interval_minutes: None,
    };
    let next = next_run_at(&schedule, now).expect("a daily schedule always has a next run");

    assert!(next > now);
    assert!(
        next - now <= 24 * 60 * 60 * 1000 + 60 * 60 * 1000,
        "daily means within ~a day"
    );
    let next_s = (next / 1000) as libc::time_t;
    let parts = local_time_parts(next_s).expect("the local time can be read");
    assert_eq!(parts.tm_hour, 9);
    assert_eq!(parts.tm_min, 30);
}

#[test]
fn a_weekday_schedule_never_lands_on_a_weekend() {
    let now = crate::store::now_millis();
    let schedule = AutomationSchedule {
        days: vec![1, 2, 3, 4, 5],
        hour: 23,
        minute: 0,
        interval_minutes: None,
    };
    let next = next_run_at(&schedule, now).expect("weekdays always come around");
    let next_s = (next / 1000) as libc::time_t;
    let parts = local_time_parts(next_s).expect("the local time can be read");
    assert!(
        (1..=5).contains(&parts.tm_wday),
        "landed on tm_wday {}",
        parts.tm_wday
    );
    assert!(next > now);
    assert!(
        next - now <= 4 * 24 * 60 * 60 * 1000,
        "at most a long weekend away"
    );
}

#[test]
fn the_next_run_is_strictly_in_the_future_even_at_the_named_minute() {
    let now = crate::store::now_millis();
    let schedule = AutomationSchedule {
        days: vec![],
        hour: 12,
        minute: 0,
        interval_minutes: None,
    };
    let first = next_run_at(&schedule, now).unwrap();
    // Asking again exactly at the fire moment must aim at the following day.
    let second = next_run_at(&schedule, first).unwrap();
    assert!(second > first);
    assert!(second - first >= 23 * 60 * 60 * 1000);
}

/* --- the due decision --- */

#[test]
fn due_respects_enabled_grace_and_missed_windows() {
    let mut automation = validate_draft(&draft("n"), "auto_1".to_string(), 0).unwrap();
    automation.schedule = Some(AutomationSchedule {
        days: vec![],
        hour: 9,
        minute: 0,
        interval_minutes: None,
    });
    automation.grace_ms = 1_000;
    automation.next_run_at = Some(10_000);

    assert_eq!(due(&automation, 9_999), DueDecision::Wait);
    assert_eq!(due(&automation, 10_000), DueDecision::Run);
    assert_eq!(due(&automation, 11_000), DueDecision::Run);
    assert_eq!(due(&automation, 11_001), DueDecision::SkipMissed);

    automation.enabled = false;
    assert_eq!(due(&automation, 11_000), DueDecision::Wait);

    automation.enabled = true;
    automation.schedule = None;
    assert_eq!(due(&automation, 11_000), DueDecision::Wait);
}

/* --- statuses --- */

#[test]
fn live_and_terminal_statuses_are_disjoint() {
    for status in [
        AutomationRunStatus::Preparing,
        AutomationRunStatus::Running,
        AutomationRunStatus::Verifying,
    ] {
        assert!(status.is_live());
    }
    for status in [
        AutomationRunStatus::Skipped,
        AutomationRunStatus::AwaitingApproval,
        AutomationRunStatus::Passed,
        AutomationRunStatus::Failed,
        AutomationRunStatus::Cancelled,
        AutomationRunStatus::Approved,
        AutomationRunStatus::Discarded,
    ] {
        assert!(!status.is_live());
    }
}

/* --- retry feedback --- */

#[test]
fn feedback_carries_the_failing_checks_and_stays_bounded() {
    let text = feedback_prompt("Fix the login flow.", &gate(false), 1);
    assert!(text.contains("Fix the login flow."));
    assert!(text.contains("`npm test` failed with exit code 1."));
    assert!(text.contains("login.spec"));

    let mut huge = gate(false);
    huge.checks[0].output_tail = "x".repeat(200_000);
    let bounded = feedback_prompt(&"p".repeat(MAX_PROMPT_BYTES), &huge, 2);
    assert!(bounded.len() <= MAX_PROMPT_BYTES + 8 * 1024 + 4);
}

#[test]
fn passing_checks_are_not_repeated_back_to_the_agent() {
    let text = feedback_prompt("Task.", &gate(true), 1);
    assert!(!text.contains("npm test"), "a passed check is not feedback");
}

/* --- timeline redaction --- */

#[test]
fn timeline_events_never_store_a_secret() {
    let mut record = run("r1", AutomationRunStatus::Running);
    record.push_event(
        1,
        "agent",
        "exported ANTHROPIC_API_KEY=sk-ant-abc123def456ghi789jkl012",
        Some("token: ghp_abcdefghijklmnopqrstuvwxyz123456".to_string()),
    );
    let stored = serde_json::to_string(&record.timeline).unwrap();
    assert!(!stored.contains("sk-ant-abc123def456ghi789jkl012"));
    assert!(!stored.contains("ghp_abcdefghijklmnopqrstuvwxyz123456"));
}

/* --- the result envelope --- */

#[test]
fn a_json_envelope_yields_the_result_and_cost() {
    let output = "some banner\n{\"type\":\"result\",\"result\":\"Fixed the race.\",\"total_cost_usd\":0.42}\n";
    let (text, cost) = parse_result_envelope(output).unwrap();
    assert_eq!(text, "Fixed the race.");
    assert_eq!(cost, Some(0.42));

    assert_eq!(parse_result_envelope("plain text, no JSON"), None);
    assert_eq!(parse_result_envelope("{\"no_result\":true}"), None);
}

/* --- stats --- */

#[test]
fn stats_roll_up_only_this_automations_finished_runs() {
    let mut other = run("other", AutomationRunStatus::Passed);
    other.automation_id = "auto_2".to_string();
    let runs = vec![
        run("r1", AutomationRunStatus::Passed),
        run("r2", AutomationRunStatus::Failed),
        run("r3", AutomationRunStatus::AwaitingApproval),
        run("r4", AutomationRunStatus::Running),
        run("r5", AutomationRunStatus::Skipped),
        other,
    ];
    let rolled = stats("auto_1", &runs);

    assert_eq!(rolled.total_runs, 4, "a live run is not history yet");
    assert_eq!(rolled.passed_runs, 2);
    assert_eq!(rolled.failed_runs, 1);
    assert_eq!(rolled.average_duration_ms, Some(60_000));
    assert!(rolled.last_success_at.is_some());
    assert!(rolled.last_failure_at.is_some());
}

/* --- proof --- */

#[test]
fn the_proof_copies_gate_evidence_and_never_invents_a_verdict() {
    let automation = validate_draft(&draft("Nightly"), "auto_1".to_string(), 0).unwrap();
    let mut passed = run("r1", AutomationRunStatus::AwaitingApproval);
    passed.gate = Some(gate(true));
    let report = proof(&automation, &passed, None);
    assert_eq!(report.checks.len(), 1);
    assert_eq!(report.checks[0].evidence_path, "/logs/test.log");
    assert!(report.verdict.contains("await"));

    let unverified = run("r2", AutomationRunStatus::AwaitingApproval);
    let report = proof(&automation, &unverified, None);
    assert!(
        report.verdict.contains("unverified"),
        "no gate must never read as passed: {}",
        report.verdict
    );

    let mut failed = run("r3", AutomationRunStatus::Failed);
    failed.failure_reason = Some("Verification failed after 3 attempts.".to_string());
    let report = proof(&automation, &failed, None);
    assert_eq!(report.verdict, "Verification failed after 3 attempts.");
}

/* --- the stack bridge --- */

#[test]
fn the_stack_bridge_carries_the_fields_stack_functions_read() {
    let mut attempt = run("r1", AutomationRunStatus::AwaitingApproval);
    attempt.gate = Some(gate(true));
    let bridged = stack_record(&attempt);

    assert_eq!(bridged.id, attempt.id);
    assert_eq!(bridged.worktree_path, attempt.worktree_path);
    assert_eq!(bridged.branch, attempt.branch);
    assert_eq!(bridged.base_commit, attempt.base_commit);
    assert_eq!(bridged.gate, attempt.gate);
}
