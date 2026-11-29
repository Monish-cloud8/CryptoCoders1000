// Diagnostic reproductions, not desired-behavior regression tests.
// These assert the defects observed in the 2026-09-07 working tree.
use crate::proofcheck::{detectors, discovery, orchestrator, plan, scan};
use crate::proofcheck::scanners::{OsvScanner, SecurityToolAdapter};
use serde_json::json;

fn osv(vulnerabilities: serde_json::Value) -> Vec<scan::Finding> {
    OsvScanner.parse(&json!({"results": [{
        "source": {"path": "package-lock.json"},
        "packages": [{"package": {"name": "actual-package", "version": "2.4.0", "ecosystem": "npm"},
                      "vulnerabilities": vulnerabilities}]
    }]}).to_string(), 1)
}

#[test]
fn audit_reproduces_cvss_vector_downgraded_to_medium() {
    let findings = osv(json!([{"id": "AUDIT-1", "severity": [{"type": "CVSS_V3",
        "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}]}]));
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].severity, scan::Severity::Medium);
}

#[test]
fn audit_reproduces_fix_selected_from_wrong_package() {
    let findings = osv(json!([{"id": "AUDIT-2", "affected": [
        {"package": {"name": "unrelated-package", "ecosystem": "npm"},
         "ranges": [{"type": "SEMVER", "events": [{"introduced": "0"}, {"fixed": "1.0.1"}]}]},
        {"package": {"name": "actual-package", "ecosystem": "npm"},
         "ranges": [{"type": "SEMVER", "events": [{"introduced": "0"}, {"fixed": "2.4.1"}]}]}
    ]}]));
    assert_eq!(findings[0].fixed_version.as_deref(), Some("1.0.1"));
    assert!(findings[0].recommendation.contains("actual-package to 1.0.1"));
}

#[test]
fn audit_reproduces_distinct_cves_collapsed_by_cwe() {
    let findings = osv(json!([
        {"id": "CVE-2099-0001", "summary": "First distinct issue",
         "database_specific": {"cwe_ids": ["CWE-79"], "severity": "HIGH"}},
        {"id": "CVE-2099-0002", "summary": "Second distinct issue",
         "database_specific": {"cwe_ids": ["CWE-79"], "severity": "HIGH"}}
    ]));
    assert_eq!(findings.len(), 2);
    assert_eq!(scan::finalize(findings).len(), 1);
}

#[test]
fn audit_reproduces_unconfirmed_severity_promoted_by_merge() {
    let mut confirmed = osv(json!([{"id": "AUDIT-3", "summary": "Confirmed medium",
        "database_specific": {"cwe_ids": ["CWE-79"], "severity": "MEDIUM"}}])).remove(0);
    confirmed.file = Some("src/routes.ts".into());
    let mut suspicion = confirmed.clone();
    suspicion.code = "different-agent-claim".into();
    suspicion.title = "Unverified critical".into();
    suspicion.status = scan::FindingStatus::Likely;
    suspicion.severity = scan::Severity::Critical;
    suspicion.start_line = Some(200);
    let merged = scan::finalize(vec![confirmed, suspicion]);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].status, scan::FindingStatus::Confirmed);
    assert_eq!(merged[0].severity, scan::Severity::Critical);
    assert_eq!(scan::score(&merged, &scan::EvaluatedStages::default(), scan::ScanMode::Full).verdict,
               scan::Verdict::BlockedByCritical);
}

#[test]
fn audit_reproduces_multiline_sql_flow_missed_by_static_detector() {
    let files = vec!["src/route.ts".to_string()];
    let one_line = detectors::scan(&files, &|_| Some("db.query('SELECT * FROM users WHERE id=' + req.query.id);".into()), 1);
    assert!(one_line.findings.iter().any(|f| f.cwe_id.as_deref() == Some("CWE-89")));
    let split = detectors::scan(&files, &|_| Some("const id = req.query.id;\ndb.query('SELECT * FROM users WHERE id=' + id);".into()), 1);
    assert!(split.findings.is_empty());
}

struct Host { root: std::path::PathBuf, build_ok: bool, scanner: bool }
impl orchestrator::ScanHost for Host {
    fn now(&self) -> u64 { 1 }
    fn cancelled(&self) -> bool { false }
    fn emit(&self, _: &scan::ScanRecord) {}
    fn git_status(&self) -> Option<String> { Some(String::new()) }
    fn run_command(&self, _: &str, _: &[String], _: u64) -> orchestrator::CommandOutcome {
        orchestrator::CommandOutcome { ran: true, code: Some(if self.build_ok { 0 } else { 1 }),
            stdout: String::new(), stderr: if self.build_ok { String::new() } else { "compile failure".into() } }
    }
    fn scanner_available(&self, name: &str) -> bool { self.scanner && name == "osv-scanner" }
    fn run_scanner(&self, _: &str, _: &[String], _: u64) -> Option<String> { Some("{\"results\":[]}".into()) }
    fn run_agent(&self, _: &str, _: u64) -> Option<String> { None }
    fn context_for(&self, _: plan::StageKind) -> String { String::new() }
    fn source_file_count(&self) -> u32 { 1 }
    fn project_dir(&self) -> &std::path::Path { &self.root }
    fn authorized_target(&self) -> Option<crate::proofcheck::tools::AuthorizedTarget> { None }
    fn source_files(&self, _: usize) -> Vec<String> { vec!["package.json".into()] }
    fn read_file(&self, _: &str) -> Option<String> { Some("{}".into()) }
    fn search_code(&self, _: &str) -> Vec<String> { vec![] }
    fn send_authorized_local_request(&self, _: &str, _: &str) -> Option<String> { None }
    fn stop_local_target(&self) {}
}

fn run_fixture(build_ok: bool, scanner: bool) -> scan::ScanRecord {
    let dir = crate::testutil::TempDir::new("proofcheck-accuracy-audit");
    std::fs::write(dir.path().join("package.json"), "{}").unwrap();
    let profile = discovery::discover(dir.path());
    let mode = scan::ScanMode::Full;
    let stage_plan = plan::build_plan(&profile, mode);
    let mut record = scan::ScanRecord {
        id: "audit".into(), workspace_id: "audit".into(), number: 1, mode,
        status: scan::ScanStatus::Queued, profile, started_at: 0, finished_at: None,
        stages: stage_plan.initial_stages(), timeline: vec![], findings: vec![], coverage: vec![],
        breakdown: None, summary: None, final_review: None, agent_runtime: None,
        checks_skipped: vec![], tools_unavailable: vec![], files_analyzed: 0,
        dependencies_checked: 0, routes_tested: 0, repo_dirty_before: false,
        repo_modified: false, failure_reason: None, investigation: None,
    };
    orchestrator::drive(&mut record, &stage_plan, &Host { root: dir.path().into(), build_ok, scanner });
    record
}

#[test]
fn audit_reproduces_failed_commands_omitted_from_initial_score() {
    let record = run_fixture(false, false);
    assert!(record.findings.iter().any(|f| f.category == scan::Category::Build));
    let initial = record.breakdown.as_ref().unwrap();
    let rescored = scan::score(&record.findings, &orchestrator::evaluated_from_stages(&record), record.mode);
    assert_eq!(initial.launch_score, 100);
    assert!(rescored.launch_score < initial.launch_score);
    eprintln!("Failed command fixture: initial score {}, re-score {}", initial.launch_score, rescored.launch_score);
}

#[test]
fn audit_reproduces_empty_scanner_report_claiming_manifest_coverage_and_lost_security_score() {
    let record = run_fixture(true, true);
    assert_eq!(record.dependencies_checked, record.profile.manifests.len() as u32);
    assert!(record.dependencies_checked > 0);
    assert!(record.stages.iter().any(|s| s.id == "dependency" && s.state == scan::StageState::Complete));
    assert!(record.stages.iter().any(|s| s.id == "investigation" && s.state == scan::StageState::Complete));
    assert_eq!(record.breakdown.as_ref().unwrap().security_score, None);
    let rescored = scan::score(&record.findings, &orchestrator::evaluated_from_stages(&record), record.mode);
    assert_eq!(rescored.security_score, Some(100));
}
