use super::*;

fn spec(url: &str) -> ProofCheckSpec {
    ProofCheckSpec {
        target_url: url.to_string(),
        project_id: None,
        preset: ProofCheckPreset::Standard,
        max_pages: None,
        max_duration_ms: None,
        priority_paths: Vec::new(),
        ignore_paths: Vec::new(),
        allow_destructive: false,
        username: None,
        password: None,
    }
}

fn finding(
    code: &str,
    severity: Severity,
    category: Category,
    pages: &[&str],
) -> ProofCheckFinding {
    ProofCheckFinding {
        id: String::new(),
        code: code.to_string(),
        title: format!("finding {code}"),
        severity,
        category,
        status: FindingStatus::Confirmed,
        confidence: Confidence::High,
        page: pages.first().unwrap_or(&"/").to_string(),
        pages_affected: pages.iter().map(|page| page.to_string()).collect(),
        detected_by: TesterRole::Functional,
        expected: "expected".to_string(),
        actual: "actual".to_string(),
        impact: "impact".to_string(),
        reproduction: Vec::new(),
        suggested_fix: None,
        evidence: Vec::new(),
        discovered_at: 1,
    }
}

fn run_with(findings: Vec<ProofCheckFinding>) -> ProofCheckRunRecord {
    let mut run = validate_spec(
        &spec("http://localhost:3000"),
        "prun_test".to_string(),
        1,
        1000,
    )
    .expect("valid spec");
    for agent in &mut run.agents {
        agent.state = AgentState::Complete;
    }
    run.pages_discovered = 10;
    run.pages_tested = 8;
    run.checks_completed = 40;
    run.findings = findings;
    run
}

/* --- validation --- */

#[test]
fn a_spec_needs_a_web_address() {
    assert!(validate_spec(&spec("file:///etc/passwd"), "x".into(), 1, 0).is_err());
    assert!(validate_spec(&spec(""), "x".into(), 1, 0).is_err());
    assert!(validate_spec(&spec("https://example.com"), "x".into(), 1, 0).is_ok());
}

#[test]
fn target_types_come_from_the_address_and_project() {
    let localhost = validate_spec(&spec("http://localhost:3000"), "x".into(), 1, 0).unwrap();
    assert_eq!(localhost.target_type, ProofCheckTargetType::Localhost);
    let remote = validate_spec(&spec("https://example.com"), "x".into(), 1, 0).unwrap();
    assert_eq!(remote.target_type, ProofCheckTargetType::Url);
    let mut with_project = spec("http://localhost:3000");
    with_project.project_id = Some("proj_1".to_string());
    let project = validate_spec(&with_project, "x".into(), 1, 0).unwrap();
    assert_eq!(project.target_type, ProofCheckTargetType::Project);
}

#[test]
fn scope_paths_must_be_rooted_and_bounded() {
    let mut bad = spec("http://localhost:3000");
    bad.priority_paths = vec!["checkout".to_string()];
    assert!(validate_spec(&bad, "x".into(), 1, 0).is_err());
    let mut good = spec("http://localhost:3000");
    good.priority_paths = vec!["/checkout".to_string()];
    good.ignore_paths = vec!["/admin".to_string()];
    assert!(validate_spec(&good, "x".into(), 1, 0).is_ok());
}

#[test]
fn limits_are_clamped_not_trusted() {
    let mut wild = spec("http://localhost:3000");
    wild.max_pages = Some(10_000);
    wild.max_duration_ms = Some(1);
    let run = validate_spec(&wild, "x".into(), 1, 0).unwrap();
    assert_eq!(run.max_pages, 60);
    assert_eq!(run.max_duration_ms, 30_000);
}

#[test]
fn credentials_mark_the_record_but_never_enter_it() {
    let mut with_auth = spec("http://localhost:3000");
    with_auth.username = Some("tester@example.com".to_string());
    with_auth.password = Some("hunter2-secret".to_string());
    let run = validate_spec(&with_auth, "x".into(), 1, 0).unwrap();
    assert!(run.auth_provided);
    let serialized = serde_json::to_string(&run).expect("serializable");
    assert!(!serialized.contains("hunter2-secret"));
    assert!(!serialized.contains("tester@example.com"));
}

#[test]
fn quick_preset_skips_the_deep_testers_and_says_so() {
    let mut quick = spec("http://localhost:3000");
    quick.preset = ProofCheckPreset::Quick;
    let run = validate_spec(&quick, "x".into(), 1, 0).unwrap();
    let state_of = |role: TesterRole| {
        run.agents
            .iter()
            .find(|agent| agent.role == role)
            .unwrap()
            .state
    };
    assert_eq!(state_of(TesterRole::Functional), AgentState::Waiting);
    assert_eq!(state_of(TesterRole::Responsive), AgentState::Skipped);
    assert_eq!(state_of(TesterRole::Accessibility), AgentState::Skipped);
}

/* --- crawl containment --- */

#[test]
fn the_crawl_never_leaves_the_target_origin() {
    let origin = "https://myapp.com";
    assert!(in_scope("https://myapp.com/pricing", origin, &[]));
    assert!(!in_scope("https://evil.com/pricing", origin, &[]));
    assert!(!in_scope("https://sub.myapp.com/", origin, &[]));
    assert!(!in_scope("https://myapp.com:8443/", origin, &[]));
    assert!(!in_scope("not a url", origin, &[]));
}

#[test]
fn ignored_paths_are_out_of_scope_including_children() {
    let origin = "http://localhost:3000";
    let ignored = vec!["/admin".to_string()];
    assert!(!in_scope("http://localhost:3000/admin", origin, &ignored));
    assert!(!in_scope(
        "http://localhost:3000/admin/users",
        origin,
        &ignored
    ));
    assert!(in_scope(
        "http://localhost:3000/administrata",
        origin,
        &ignored
    ));
}

#[test]
fn local_origins_are_recognised() {
    assert!(is_local_origin("http://localhost:3000"));
    assert!(is_local_origin("http://127.0.0.1:8080"));
    assert!(!is_local_origin("https://myapp.com"));
}

/* --- scoring --- */

#[test]
fn scoring_is_deterministic() {
    let findings = vec![
        finding(
            "a",
            Severity::Critical,
            Category::Functionality,
            &["/checkout"],
        ),
        finding("b", Severity::Minor, Category::UiUx, &["/", "/about"]),
    ];
    let all = Category::ALL.to_vec();
    assert_eq!(score(&findings, &all), score(&findings, &all));
}

#[test]
fn penalties_stay_inside_their_documented_ranges() {
    let wide = finding(
        "a",
        Severity::Critical,
        Category::Functionality,
        &["/a", "/b", "/c", "/d", "/e", "/f"],
    );
    let breakdown = score(&[wide], &Category::ALL);
    let entry = &breakdown.penalties[0];
    assert!(entry.penalty >= 20.0 && entry.penalty <= 35.0);
    let narrow = finding("b", Severity::Minor, Category::UiUx, &["/a"]);
    let breakdown = score(&[narrow], &Category::ALL);
    assert!(breakdown.penalties[0].penalty >= 1.0 && breakdown.penalties[0].penalty <= 5.0);
}

#[test]
fn a_broad_critical_costs_more_than_an_isolated_one() {
    let isolated = score(
        &[finding(
            "a",
            Severity::Critical,
            Category::Functionality,
            &["/x"],
        )],
        &Category::ALL,
    );
    let broad = score(
        &[finding(
            "a",
            Severity::Critical,
            Category::Functionality,
            &["/x", "/y", "/z"],
        )],
        &Category::ALL,
    );
    let category_score = |breakdown: &ScoreBreakdown| {
        breakdown
            .categories
            .iter()
            .find(|entry| entry.category == Category::Functionality)
            .unwrap()
            .score
            .unwrap()
    };
    assert!(category_score(&broad) < category_score(&isolated));
}

#[test]
fn category_scores_never_go_below_zero() {
    let pile: Vec<ProofCheckFinding> = (0..10)
        .map(|index| {
            finding(
                &format!("crit-{index}"),
                Severity::Critical,
                Category::Functionality,
                &["/"],
            )
        })
        .collect();
    let breakdown = score(&pile, &Category::ALL);
    let functionality = breakdown
        .categories
        .iter()
        .find(|entry| entry.category == Category::Functionality)
        .unwrap();
    assert_eq!(functionality.score, Some(0));
}

#[test]
fn needs_review_findings_never_move_the_score() {
    let mut suspicion = finding("a", Severity::Critical, Category::Functionality, &["/"]);
    suspicion.status = FindingStatus::NeedsReview;
    let breakdown = score(&[suspicion], &Category::ALL);
    assert!(breakdown.penalties.is_empty());
    assert_eq!(breakdown.overall, 100);
}

#[test]
fn skipped_categories_are_excluded_and_weights_renormalised() {
    let evaluated = vec![Category::Functionality, Category::Reliability];
    let breakdown = score(&[], &evaluated);
    for entry in &breakdown.categories {
        match entry.category {
            Category::Functionality | Category::Reliability => assert_eq!(entry.score, Some(100)),
            _ => assert_eq!(entry.score, None),
        }
    }
    // Both evaluated categories are perfect, so the renormalised mean is 100 —
    // not dragged down by categories that never ran, and not counting them
    // as passed either.
    assert_eq!(breakdown.overall, 100);
}

#[test]
fn nothing_evaluated_scores_zero_not_a_hundred() {
    let breakdown = score(&[], &[]);
    assert_eq!(breakdown.overall, 0);
}

#[test]
fn the_weights_match_their_documentation() {
    let total: u32 = Category::ALL
        .iter()
        .map(|category| category.weight_pct())
        .sum();
    assert_eq!(total, 100);
    assert_eq!(Category::Functionality.weight_pct(), 30);
    assert_eq!(Category::Performance.weight_pct(), 15);
}

/* --- verdict --- */

#[test]
fn a_confirmed_critical_prevents_a_ready_verdict() {
    assert_eq!(verdict(1, 0, Some(90), 10, true, false), Verdict::NotReady);
}

#[test]
fn majors_warn_and_pile_up_to_not_ready() {
    assert_eq!(
        verdict(0, 1, Some(90), 10, true, false),
        Verdict::ReadyWithWarnings
    );
    assert_eq!(verdict(0, 5, Some(90), 10, true, false), Verdict::NotReady);
}

#[test]
fn clean_completed_tests_are_ready() {
    assert_eq!(
        verdict(0, 0, Some(90), 10, true, false),
        Verdict::ReadyToShip
    );
}

#[test]
fn not_being_able_to_test_never_means_ready() {
    assert_eq!(
        verdict(0, 0, Some(90), 0, true, false),
        Verdict::Inconclusive
    );
    assert_eq!(
        verdict(0, 0, Some(90), 10, false, false),
        Verdict::Inconclusive
    );
    assert_eq!(
        verdict(0, 0, Some(10), 10, true, false),
        Verdict::Inconclusive
    );
    assert_eq!(verdict(0, 0, None, 10, true, false), Verdict::Inconclusive);
}

#[test]
fn a_login_wall_never_answered_is_inconclusive_not_ready() {
    // A clean bill of health for a login screen says nothing about the
    // product behind it.
    assert_eq!(
        verdict(0, 0, Some(100), 1, true, true),
        Verdict::Inconclusive
    );
    // Signing in successfully clears the block and the normal rules apply.
    assert_eq!(
        verdict(0, 0, Some(100), 1, true, false),
        Verdict::ReadyToShip
    );
}

/* --- coverage and confidence --- */

#[test]
fn coverage_is_tested_over_discovered() {
    assert_eq!(coverage_pct(8, 10), Some(80));
    assert_eq!(coverage_pct(0, 0), None);
}

#[test]
fn skipped_and_failed_work_reduces_confidence_rather_than_passing() {
    let complete: Vec<ProofCheckAgent> = TesterRole::ALL
        .iter()
        .map(|role| ProofCheckAgent {
            role: *role,
            state: AgentState::Complete,
            activity: String::new(),
            findings: 0,
            checks_completed: 1,
        })
        .collect();
    let standard = ProofCheckPreset::Standard;
    assert_eq!(
        confidence(Some(90), &complete, standard, false),
        Confidence::High
    );

    let mut one_failed = complete.clone();
    one_failed[2].state = AgentState::Failed;
    assert_eq!(
        confidence(Some(90), &one_failed, standard, false),
        Confidence::Medium
    );

    // A tester the preset asked for that ended up skipped leaves ground
    // untested, which is exactly what confidence is for.
    let mut one_skipped = complete.clone();
    one_skipped[3].state = AgentState::Skipped;
    assert_eq!(
        confidence(Some(90), &one_skipped, standard, false),
        Confidence::Medium
    );

    assert_eq!(
        confidence(Some(50), &complete, standard, false),
        Confidence::Medium
    );
    assert_eq!(
        confidence(Some(20), &complete, standard, false),
        Confidence::Low
    );
    // A login wall the run never got past.
    assert_eq!(
        confidence(Some(90), &complete, standard, true),
        Confidence::Medium
    );
}

#[test]
fn a_quick_check_is_never_a_high_confidence_answer() {
    // Quick deliberately tests less, so it cannot claim the same certainty
    // as a full pass — and its own skipped roles must not double-count.
    let agents: Vec<ProofCheckAgent> = TesterRole::ALL
        .iter()
        .map(|role| ProofCheckAgent {
            role: *role,
            state: if ProofCheckPreset::Quick.runs_role(*role) {
                AgentState::Complete
            } else {
                AgentState::Skipped
            },
            activity: String::new(),
            findings: 0,
            checks_completed: 1,
        })
        .collect();
    assert_eq!(
        confidence(Some(100), &agents, ProofCheckPreset::Quick, false),
        Confidence::Medium
    );
}

/* --- deduplication --- */

#[test]
fn the_same_check_across_pages_merges_into_one_finding() {
    let merged = dedupe(vec![
        finding(
            "missing-alt",
            Severity::Minor,
            Category::Accessibility,
            &["/"],
        ),
        finding(
            "missing-alt",
            Severity::Minor,
            Category::Accessibility,
            &["/about"],
        ),
        finding(
            "missing-alt",
            Severity::Minor,
            Category::Accessibility,
            &["/"],
        ),
    ]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].pages_affected, vec!["/", "/about"]);
}

#[test]
fn different_checks_never_merge() {
    let merged = dedupe(vec![
        finding(
            "missing-alt",
            Severity::Minor,
            Category::Accessibility,
            &["/"],
        ),
        finding(
            "missing-label",
            Severity::Major,
            Category::Accessibility,
            &["/"],
        ),
    ]);
    assert_eq!(merged.len(), 2);
}

/* --- the reviewer --- */

#[test]
fn review_assigns_ids_and_stores_the_breakdown_it_scored_with() {
    let mut run = run_with(vec![
        finding("b", Severity::Minor, Category::UiUx, &["/"]),
        finding(
            "a",
            Severity::Critical,
            Category::Functionality,
            &["/checkout"],
        ),
    ]);
    review(&mut run, 2000);
    assert_eq!(run.findings[0].id, "BUG-001");
    // Criticals sort first regardless of discovery order.
    assert_eq!(run.findings[0].severity, Severity::Critical);
    let breakdown = run.breakdown.as_ref().expect("breakdown stored");
    assert_eq!(run.score, Some(breakdown.overall));
    // The stored breakdown reproduces the score exactly.
    let recomputed = score(
        &run.findings,
        &breakdown
            .categories
            .iter()
            .filter(|entry| entry.score.is_some())
            .map(|entry| entry.category)
            .collect::<Vec<_>>(),
    );
    assert_eq!(recomputed.overall, breakdown.overall);
    assert_eq!(run.verdict, Some(Verdict::NotReady));
}

#[test]
fn a_clean_run_never_claims_zero_bugs() {
    let mut run = run_with(Vec::new());
    review(&mut run, 2000);
    let summary = run.summary.expect("summary");
    assert!(summary.contains("No release-blocking issues were discovered"));
    let lowered = summary.to_lowercase();
    assert!(!lowered.contains("zero bugs"));
    assert!(!lowered.contains("bug free"));
    assert!(!lowered.contains("100% safe"));
    assert_eq!(run.verdict, Some(Verdict::ReadyToShip));
}

#[test]
fn an_untestable_run_reviews_as_inconclusive() {
    let mut run = run_with(Vec::new());
    run.pages_tested = 0;
    run.pages_discovered = 0;
    review(&mut run, 2000);
    assert_eq!(run.verdict, Some(Verdict::Inconclusive));
    let review = run.production_review.expect("review");
    assert_eq!(review.verdict, Verdict::Inconclusive);
}

#[test]
fn the_production_review_names_blockers_and_next_steps() {
    let mut run = run_with(vec![finding(
        "a",
        Severity::Critical,
        Category::Functionality,
        &["/checkout"],
    )]);
    review(&mut run, 2000);
    let review = run.production_review.expect("review");
    assert_eq!(review.verdict, Verdict::NotReady);
    assert!(review.biggest_risk.is_some());
    assert!(!review.before_shipping.is_empty());
    assert!(review
        .before_shipping
        .iter()
        .any(|step| step.contains("Re-run ProofCheck")));
}

/* --- redaction and bounds --- */

#[test]
fn timeline_events_are_redacted_on_the_way_in() {
    let mut run = run_with(Vec::new());
    run.push_event(
        1,
        "agent",
        "authorization: Bearer sk-abc123secretvalue",
        None,
    );
    let last = run.timeline.last().expect("event");
    assert!(!last.message.contains("sk-abc123secretvalue"));
}

#[test]
fn the_timeline_is_bounded() {
    let mut run = run_with(Vec::new());
    for index in 0..(MAX_TIMELINE_EVENTS + 50) {
        run.push_event(index as u64, "agent", "event", None);
    }
    assert_eq!(run.timeline.len(), MAX_TIMELINE_EVENTS);
}

/* --- engine helpers --- */

#[test]
fn malformed_page_answers_are_no_data_never_errors() {
    assert!(engine::parse_payload("").is_none());
    assert!(engine::parse_payload("not json").is_none());
    assert!(engine::parse_payload("\"{broken").is_none());
    let value = engine::parse_payload("\"{\\\"a\\\":1}\"").expect("double-encoded json");
    assert_eq!(value.get("a").and_then(serde_json::Value::as_u64), Some(1));
}

#[test]
fn message_codes_collapse_ids_so_repeats_merge() {
    let a = engine::message_code("console-error", "Error: item 4132 not found");
    let b = engine::message_code("console-error", "Error: item 9257 not found");
    assert_eq!(a, b);
    let c = engine::message_code("console-error", "TypeError: undefined is not a function");
    assert_ne!(a, c);
}

#[test]
fn a_major_pileup_blocks_launch_without_contradicting_itself() {
    let mut run = run_with(
        (0..5)
            .map(|index| {
                finding(
                    &format!("major-{index}"),
                    Severity::Major,
                    Category::Functionality,
                    &["/"],
                )
            })
            .collect(),
    );
    review(&mut run, 2000);
    assert_eq!(run.verdict, Some(Verdict::NotReady));
    let summary = run.summary.expect("summary");
    // The verdict and the prose must tell one story.
    assert!(!summary.contains("No release-blocking issues"));
    assert!(summary.contains("NOT READY"));
}

#[test]
fn a_reviewed_run_survives_a_json_round_trip_exactly() {
    // The workspace store persists records as JSON with an atomic rename;
    // a lossless serde round trip is what makes a reopened report identical.
    let mut run = run_with(vec![
        finding(
            "a",
            Severity::Critical,
            Category::Functionality,
            &["/checkout"],
        ),
        finding("b", Severity::Minor, Category::UiUx, &["/", "/about"]),
    ]);
    review(&mut run, 2000);
    let json = serde_json::to_string(&run).expect("serializable");
    let restored: ProofCheckRunRecord = serde_json::from_str(&json).expect("parsable");
    assert_eq!(run, restored);
}

/* --- persistence and restart --- */

/// Legacy import paths that do not exist, so a load exercises only the
/// workspace file itself.
fn absent_legacy() -> crate::records::LegacyFiles<'static> {
    crate::records::LegacyFiles {
        task_state: std::path::Path::new("/does/not/exist/task-state.json"),
        recent_projects: std::path::Path::new("/does/not/exist/recent-projects.json"),
    }
}

#[test]
fn run_history_survives_a_save_and_reload() {
    use crate::records::{load, save, Workspace};
    use crate::testutil::TempDir;

    let dir = TempDir::new("proofcheck-persistence");
    let file = dir.path().join("workspace.json");

    let mut finished = run_with(vec![
        finding(
            "a",
            Severity::Critical,
            Category::Functionality,
            &["/checkout"],
        ),
        finding("b", Severity::Minor, Category::UiUx, &["/"]),
    ]);
    review(&mut finished, 2000);
    finished.status = ProofCheckRunStatus::Complete;
    finished.finished_at = Some(2000);

    let mut workspace = Workspace::default();
    workspace.proofcheck_runs.push(finished.clone());
    save(&file, &workspace).expect("workspace saves");

    let reloaded = load(&file, absent_legacy());
    assert_eq!(reloaded.proofcheck_runs.len(), 1);
    // The whole report comes back: findings, evidence, breakdown, verdict.
    assert_eq!(reloaded.proofcheck_runs[0], finished);
    assert_eq!(reloaded.proofcheck_runs[0].verdict, Some(Verdict::NotReady));
    assert!(reloaded.proofcheck_runs[0].breakdown.is_some());
}

#[test]
fn a_workspace_written_before_proofcheck_loads_as_empty() {
    use crate::records::load;
    use crate::testutil::TempDir;

    let dir = TempDir::new("proofcheck-migration");
    let file = dir.path().join("workspace.json");
    // A version-18 file has no proofcheck_runs key at all.
    std::fs::write(
        &file,
        r#"{"version":18,"projects":[],"tasks":[],"plans":[],"agentRuns":[],"agentEvents":[],"evidence":[],"reviewResults":[]}"#,
    )
    .expect("fixture writes");

    let reloaded = load(&file, absent_legacy());
    assert!(
        !reloaded.read_only,
        "an older file is readable, not corrupt"
    );
    assert!(reloaded.proofcheck_runs.is_empty());
}

#[test]
fn a_run_abandoned_by_a_restart_ends_rather_than_pretending_to_continue() {
    let mut live = run_with(vec![finding(
        "a",
        Severity::Major,
        Category::Functionality,
        &["/"],
    )]);
    live.status = ProofCheckRunStatus::Testing;
    let mut done = run_with(Vec::new());
    review(&mut done, 10);
    done.status = ProofCheckRunStatus::Complete;

    let mut runs = vec![live, done.clone()];
    let closed = abandon_live_runs(&mut runs, 5000);

    assert_eq!(closed, 1);
    assert_eq!(runs[0].status, ProofCheckRunStatus::Failed);
    assert_eq!(runs[0].finished_at, Some(5000));
    assert!(runs[0].failure_reason.is_some());
    // No score or verdict is invented for tests that never finished.
    assert_eq!(runs[0].score, None);
    assert_eq!(runs[0].verdict, None);
    // Findings collected before the stop are kept, and identifiable.
    assert_eq!(runs[0].findings.len(), 1);
    assert_eq!(runs[0].findings[0].id, "BUG-001");
    // A run that already finished is left exactly as it was.
    assert_eq!(runs[1], done);
}

#[test]
fn a_cancelled_run_keeps_identifiable_findings_without_a_score() {
    // What the engine does on the cancel path, as a rule rather than a
    // side effect: an unnumbered finding cannot be expanded, selected, or
    // handed to ProofSwarm.
    let mut run = run_with(vec![
        finding("b", Severity::Minor, Category::UiUx, &["/"]),
        finding("a", Severity::Critical, Category::Functionality, &["/"]),
    ]);
    finalize_findings(&mut run);
    run.status = ProofCheckRunStatus::Cancelled;

    assert_eq!(run.findings[0].id, "BUG-001");
    assert_eq!(run.findings[0].severity, Severity::Critical);
    assert_eq!(run.findings[1].id, "BUG-002");
    assert_eq!(run.score, None);
    assert_eq!(run.verdict, None);
    assert_eq!(run.summary, None);
}
