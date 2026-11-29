//! The autonomous adversarial investigation loop.
//!
//! This is the heart of the ProofCheck transformation. It is not a scanner
//! that runs a fixed checklist; it is an autonomous loop that behaves like an
//! experienced security researcher:
//!
//! ```text
//! initialize the attack-surface model
//!     ↓
//! discover (profile + deterministic signals + scanner findings)
//!     ↓
//! while budget remains and the surface is not exhausted:
//!     refresh hypotheses from the current model
//!     prioritize open hypotheses
//!     pick the highest-value one
//!     run an investigation (scoped agent + tools)
//!     collect evidence
//!     update the model and the hypothesis
//!     follow new discoveries into branches
//!     decide whether to continue
//!     ↓
//! verify important findings
//!     ↓
//! report coverage and stop reason
//! ```
//!
//! Everything side-effecting — agent runs, file reads, searches, builds,
//! runtime probes — goes through a [`ScanHost`]; the tool calls are gated by a
//! [`ToolScope`] so nothing escapes the selected project or an authorized
//! local target. A single failed investigation is recorded and the loop
//! continues; it never terminates the whole scan.

use super::agents;
use super::hypothesis::{Hypothesis, HypothesisStatus};
use super::investigation::{
    InvestigationBudget, InvestigationOutcome, InvestigationPhase, InvestigationState, StopReason,
};
use super::orchestrator::ScanHost;
use super::scan::{ScanMode, ScanRecord, ScanStatus};
use super::surface::{detect_signals, model_from_profile};
use super::tools::{AuthorizedTarget, ToolAuditLog, ToolCall, ToolKind, ToolScope};

/// Per-mode budgets. These are ceilings, not promises; coverage is reported
/// from what actually ran.
pub fn budget_for(mode: ScanMode) -> InvestigationBudget {
    match mode {
        ScanMode::Quick => InvestigationBudget {
            max_investigations: 2,
            max_duration_ms: 2 * 60 * 1000,
            max_depth: 1,
        },
        ScanMode::Standard => InvestigationBudget {
            max_investigations: 6,
            max_duration_ms: 8 * 60 * 1000,
            max_depth: 2,
        },
        ScanMode::Full => InvestigationBudget {
            max_investigations: 14,
            max_duration_ms: 18 * 60 * 1000,
            max_depth: 3,
        },
    }
}

/// The coverage percentage the loop aims for before declaring the surface
/// reasonably exhausted.
pub fn coverage_target(mode: ScanMode) -> u8 {
    match mode {
        ScanMode::Quick => 50,
        ScanMode::Standard => 65,
        ScanMode::Full => 80,
    }
}

const INVESTIGATION_TIMEOUT_MS: u64 = 4 * 60 * 1000;
const MAX_CONTEXT_FILES: usize = 30;

/// Drives the whole autonomous investigation for one scan. Assumes the scan
/// record is live. Persists and emits through the host on every meaningful
/// transition; never panics; always leaves a stop reason and coverage.
pub fn drive(scan: &mut ScanRecord, host: &dyn ScanHost) -> bool {
    let started = host.now();
    let budget = budget_for(scan.mode);
    let mut state = InvestigationState::new(budget, started, coverage_target(scan.mode));
    let scope = ToolScope {
        project_root: host.project_dir().to_path_buf(),
        authorized_target: host.authorized_target(),
    };
    let mut audit = ToolAuditLog::default();

    scan.status = ScanStatus::Investigating;
    scan.push_event(started, "investigation", "Autonomous investigation started");
    emit_progress(scan, &mut state, &audit, host);

    /* --- 1. Discovery: build the attack-surface model --- */
    state.phase = InvestigationPhase::Discovering;
    scan.push_event(
        host.now(),
        "investigation",
        "Mapping the attack surface from the project profile and source",
    );
    state.surface = model_from_profile(&scan.profile, &[], host.now());
    emit_progress(scan, &mut state, &audit, host);

    // Deterministic signals: real pattern matches on real file contents.
    let files = host.source_files(400);
    let signals = detect_signals(&files, &|path| host.read_file(path));
    for signal in &signals {
        state.ingest_signal(signal, host.now());
        scan.push_event(
            host.now(),
            "discovery",
            &format!("{} in {}", signal.kind, signal.file),
        );
    }
    // Scanner findings (OSV/Trivy) are observations *and* hypothesis seeds.
    // A scanner signal can therefore cause a reachability investigation, but
    // it does not define the complete investigation scope.
    let scanner_findings = scan.findings.clone();
    for finding in &scanner_findings {
        state.ingest_finding(finding, host.now());
    }
    state.refresh_hypotheses(host.now());
    if !state.has_work() {
        // Nothing to investigate — an empty or unreadable project stops
        // honestly instead of pretending to hunt.
        state.stop_reason = Some(StopReason::NoNewHypotheses);
        scan.push_event(
            host.now(),
            "investigation",
            "No attack surface could be discovered; nothing to investigate",
        );
    }
    emit_progress(scan, &mut state, &audit, host);

    /* --- 2. The investigation loop --- */
    state.phase = InvestigationPhase::Hypothesizing;
    scan.push_event(
        host.now(),
        "investigation",
        &format!(
            "{} — {} surface(s), {} hypothesis(es)",
            state.phase.label(),
            state.surface.nodes.len(),
            state.hypotheses.len()
        ),
    );
    loop {
        let now = host.now();
        if let Some(reason) = state.should_stop(now, host.cancelled()) {
            state.stop_reason = Some(reason);
            break;
        }
        // New surfaces discovered mid-run get hypotheses too.
        state.refresh_hypotheses(now);
        let Some(hypothesis) = state.next_hypothesis().cloned() else {
            state.stop_reason = Some(match state.coverage_reached() {
                true => StopReason::CoverageTargetMet,
                false => StopReason::NoNewHypotheses,
            });
            break;
        };

        state.phase = InvestigationPhase::Investigating;
        let surface = state.surface.node(&hypothesis.surface_id);
        let surface_label = surface.map(|n| n.kind.label()).unwrap_or("Unknown surface");
        if let Some(h) = state.hypothesis_mut(&hypothesis.id) {
            h.status = HypothesisStatus::Investigating;
        }
        scan.push_event(
            now,
            "investigation",
            &format!(
                "{} — {} — {}",
                short(&hypothesis.id),
                state.phase.label(),
                surface_label
            ),
        );
        emit_progress(scan, &mut state, &audit, host);

        // Gather scoped context with the tool layer, then run the agent.
        let context = gather_context(host, &scope, &mut audit, &hypothesis, now);
        let prompt = agents::build_investigation_prompt(&hypothesis, surface_label, &context);
        let started_at = host.now();
        let answer = host.run_agent(&prompt, INVESTIGATION_TIMEOUT_MS);
        let mut duration_ms = host.now().saturating_sub(started_at);
        let mut failure = answer
            .as_ref()
            .err()
            .copied()
            .unwrap_or(super::orchestrator::AgentRunFailure::EmptyOutput);
        let mut response_received = answer
            .as_ref()
            .map(|response| !response.trim().is_empty())
            .unwrap_or(false);

        let mut result = answer
            .as_ref()
            .ok()
            .and_then(|raw| agents::parse_investigation(raw, host.now()))
            .map(|mut parsed| {
                parsed
                    .findings
                    .retain(|finding| finding_is_in_scope(finding, host, &scope));
                parsed
            });
        // One bounded repair attempt distinguishes a transient formatting
        // failure from an unavailable agent. The malformed answer is never
        // interpreted as a finding and the retry is still inside the same
        // investigation budget.
        if result.is_none() && answer.is_ok() && !host.cancelled() {
            scan.push_event(
                host.now(),
                "investigation",
                &format!(
                    "{} returned malformed output; retrying once",
                    short(&hypothesis.id)
                ),
            );
            let retry_prompt = format!(
                "{prompt}\n\nYour previous response was rejected as malformed. Return only the required JSON object with all required arrays and a conclusion."
            );
            let retry_started = host.now();
            let retry_answer = host.run_agent(&retry_prompt, INVESTIGATION_TIMEOUT_MS);
            duration_ms = duration_ms.saturating_add(host.now().saturating_sub(retry_started));
            response_received |= retry_answer
                .as_ref()
                .map(|response| !response.trim().is_empty())
                .unwrap_or(false);
            failure = retry_answer
                .as_ref()
                .err()
                .copied()
                .unwrap_or(super::orchestrator::AgentRunFailure::EmptyOutput);
            result = retry_answer
                .as_ref()
                .ok()
                .and_then(|raw| agents::parse_investigation(raw, host.now()))
                .map(|mut parsed| {
                    parsed
                        .findings
                        .retain(|finding| finding_is_in_scope(finding, host, &scope));
                    parsed
                });
        }
        match result {
            Some(result) => {
                // Record the investigation and its evidence.
                let inv_id = state.add_investigation(
                    &hypothesis.id,
                    &hypothesis.surface_id,
                    "Investigator",
                    &prompt,
                    InvestigationOutcome::Completed,
                    None,
                    result
                        .observations
                        .iter()
                        .map(|o| super::hypothesis::Observation {
                            id: String::new(),
                            summary: o.summary.clone(),
                            source: o.source.clone(),
                            surface_id: o.surface_id.clone(),
                            at: now,
                        })
                        .collect(),
                    result.findings.clone(),
                    now,
                    duration_ms,
                );
                let _ = inv_id;

                // Update the hypothesis from the conclusion.
                let status = match result.conclusion {
                    Some(agents::InvestigationConclusion::Confirmed) => HypothesisStatus::Confirmed,
                    Some(agents::InvestigationConclusion::Rejected) => HypothesisStatus::Rejected,
                    Some(agents::InvestigationConclusion::Unresolved) => {
                        HypothesisStatus::Unresolved
                    }
                    None => HypothesisStatus::Unresolved,
                };
                if let Some(h) = state.hypothesis_mut(&hypothesis.id) {
                    h.status = status;
                    h.resolution = Some(result.rationale.clone());
                }
                // Mark the surface investigated (or deeper with findings).
                if result.findings.is_empty() {
                    state.surface.mark_investigated(&hypothesis.surface_id);
                } else {
                    state
                        .surface
                        .mark_deeply_investigated(&hypothesis.surface_id);
                }

                // Follow discoveries: first materialize only validated
                // proposals, then branch to the surface id the state assigned
                // (including a genuinely new allowlisted surface kind).
                state.add_proposed_hypotheses(result.new_hypotheses.clone(), &hypothesis.id, now);
                for proposed in &result.new_hypotheses {
                    let branch = state
                        .hypotheses
                        .iter()
                        .find(|candidate| {
                            candidate.statement == proposed.statement
                                && candidate
                                    .from_observations
                                    .iter()
                                    .any(|parent| parent == &hypothesis.id)
                        })
                        .map(|child| (child.surface_id.clone(), child.statement.clone()));
                    if let Some((surface_id, description)) = branch {
                        state.add_branch(&hypothesis.id, &surface_id, &description, now);
                    }
                }

                // New observations from the agent.
                for obs in &result.observations {
                    state.add_observation(
                        &obs.summary,
                        &obs.source,
                        obs.surface_id.as_deref(),
                        now,
                    );
                }

                // Findings flow into the scan record (still Detected; the
                // verification stage decides serious ones).
                let produced = result.findings.len();
                for finding in result.findings {
                    scan.findings.push(finding);
                }
                scan.push_event(
                    now,
                    "investigation",
                    &format!(
                        "{} → {:?}, {} finding(s), {} branch(es)",
                        short(&hypothesis.id),
                        status,
                        produced,
                        result.new_hypotheses.len()
                    ),
                );
            }
            None => {
                // Agent failed or returned malformed output. Record it, mark
                // the surface unresolved, and continue — one failure never
                // kills the scan.
                state.add_investigation(
                    &hypothesis.id,
                    &hypothesis.surface_id,
                    "Investigator",
                    &prompt,
                    InvestigationOutcome::Failed,
                    Some(if response_received {
                        "The investigation agent returned output that did not match the required evidence-backed JSON format after one retry.".to_string()
                    } else {
                        failure.description().to_string()
                    }),
                    vec![],
                    vec![],
                    now,
                    duration_ms,
                );
                if let Some(h) = state.hypothesis_mut(&hypothesis.id) {
                    h.status = HypothesisStatus::Unresolved;
                    h.resolution = Some("Investigation failed; left unresolved.".to_string());
                }
                state.surface.mark_unresolved(&hypothesis.surface_id);
                scan.push_event(
                    now,
                    "investigation",
                    &format!(
                        "{} failed (response unavailable or invalid); left unresolved",
                        short(&hypothesis.id)
                    ),
                );
            }
        }
        emit_progress(scan, &mut state, &audit, host);
    }

    /* --- 3. Runtime validation of important findings --- */
    state.phase = InvestigationPhase::Validating;
    if scope.authorized_target.is_some() {
        runtime_validate(scan, &mut state, host, &mut audit);
    }
    // Runtime validation can return early when there are no candidates; the
    // target is still ours and must always be stopped.
    host.stop_local_target();
    emit_progress(scan, &mut state, &audit, host);

    /* --- 4. Review: coverage, stop reason, counts --- */
    state.phase = InvestigationPhase::Reviewing;
    let stop_reason = state.stop_reason.unwrap_or(StopReason::BudgetExhausted);
    state.audit = audit.clone();
    let counts = state.summary_counts();
    scan.push_event(
        host.now(),
        "investigation",
        &format!(
            "Investigation ended: {} surfaces discovered, {} investigated, {} hypotheses, {} branches, {} tool call(s) executed, {} refused. {}",
            counts.surfaces_discovered,
            counts.surfaces_investigated,
            counts.hypotheses_total,
            counts.branches,
            state.audit.executed(),
            state.audit.refused(),
            stop_reason.describe()
        ),
    );
    if let Some(current) = state.current_surface_label() {
        scan.push_event(
            host.now(),
            "investigation",
            &format!("Last surface under investigation: {current}"),
        );
    }

    // Store the full investigation record on the scan so the UI and the
    // report can show what the engine actually did.
    state.audit = audit;
    let completed_investigation = state
        .investigations
        .iter()
        .any(|investigation| matches!(investigation.outcome, InvestigationOutcome::Completed));
    state.phase = InvestigationPhase::Complete;
    scan.investigation = Some(state);

    // Coverage rows: attack-surface coverage is honest discovered-vs-investigated.
    if counts.surfaces_discovered > 0 {
        scan.coverage.push(super::scan::CoverageRow {
            label: "Attack surface".into(),
            discovered: counts.surfaces_discovered,
            inspected: counts.surfaces_investigated,
        });
        scan.coverage.push(super::scan::CoverageRow {
            label: "Hypotheses".into(),
            discovered: counts.hypotheses_total,
            inspected: counts
                .hypotheses_total
                .saturating_sub(counts.hypotheses_unresolved),
        });
    }
    scan.push_event(
        host.now(),
        "investigation",
        "Autonomous investigation complete",
    );
    host.emit(scan);
    completed_investigation
}

/// Gathers scoped evidence context for an investigation using the tool layer.
/// Every tool call goes through the scope gate and lands in the audit log.
fn gather_context(
    host: &dyn ScanHost,
    scope: &ToolScope,
    audit: &mut ToolAuditLog,
    hypothesis: &Hypothesis,
    at: u64,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    // Read the files the surface points at (evidence), bounded.
    let files = host.source_files(400);
    let mut read = 0usize;
    for file in files {
        if read >= MAX_CONTEXT_FILES {
            break;
        }
        let call = ToolCall {
            tool: ToolKind::ReadFile,
            argument: file.clone(),
            at,
        };
        let allowed = scope.allows(&call);
        let content = if allowed { host.read_file(&file) } else { None };
        audit.record(
            &call,
            allowed,
            content.is_some(),
            content.as_deref().unwrap_or(""),
        );
        if let Some(text) = content {
            // The context is sent to a local agent CLI. Redact it before it
            // leaves the scanner even though the eventual finding/audit paths
            // also redact their persisted copies.
            let excerpt = crate::credentials::redact(&text.chars().take(1_200).collect::<String>());
            lines.push(format!("--- {file} ---\n{excerpt}"));
            read += 1;
        }
    }
    // A scoped code search for the surface's keywords.
    let keywords = surface_keywords(hypothesis);
    if !keywords.is_empty() {
        let call = ToolCall {
            tool: ToolKind::SearchCode,
            argument: keywords.clone(),
            at,
        };
        let allowed = scope.allows(&call);
        let hits = if allowed {
            host.search_code(&keywords)
        } else {
            vec![]
        };
        audit.record(&call, allowed, !hits.is_empty(), &hits.join("\n"));
        if !hits.is_empty() {
            lines.push(format!("--- search: {keywords} ---"));
            for hit in hits.iter().take(12) {
                lines.push(hit.clone());
            }
        }
    }
    if lines.is_empty() {
        "No source context could be read (empty project).".to_string()
    } else {
        lines.join("\n\n")
    }
}

/// A short keyword slice for the scoped search, derived from the hypothesis.
fn surface_keywords(hypothesis: &Hypothesis) -> String {
    let statement = hypothesis.statement.to_ascii_lowercase();
    let mut keywords: Vec<&str> = Vec::new();
    for (needle, keyword) in [
        ("upload", "upload"),
        ("download", "download"),
        ("authentic", "auth"),
        ("authoriz", "permission"),
        ("database", "query"),
        ("sql", "query"),
        ("ssrf", "fetch"),
        ("external", "fetch"),
        ("prompt", "prompt"),
        ("websocket", "websocket"),
        ("worker", "worker"),
        ("cli", "argv"),
        ("deserial", "parse"),
        ("command", "exec"),
        ("file", "path"),
        ("secret", "secret"),
    ] {
        if statement.contains(needle) {
            keywords.push(keyword);
        }
    }
    keywords.dedup();
    keywords.join(",")
}

/// Validates serious findings against an explicitly authorized runtime target.
/// Probes are harmless GETs to a bounded set of conventional health/root paths;
/// they capture real status/headers/body evidence but do not turn a generic
/// HTTP 200 into proof of a vulnerability. A Confirmed runtime finding must
/// carry an expected-vs-observed assertion from a controlled adversary check.
fn runtime_validate(
    scan: &mut ScanRecord,
    state: &mut InvestigationState,
    host: &dyn ScanHost,
    audit: &mut ToolAuditLog,
) {
    let Some(target) = host.authorized_target() else {
        return;
    };
    let origin = target.origin();
    // The serious, still-detected findings worth a runtime look.
    let candidates: Vec<usize> = scan
        .findings
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            matches!(
                f.status,
                super::scan::FindingStatus::Detected
                    | super::scan::FindingStatus::HighConfidence
                    | super::scan::FindingStatus::Likely
                    | super::scan::FindingStatus::NeedsReview
            ) && matches!(
                f.severity,
                super::scan::Severity::Critical | super::scan::Severity::High
            )
        })
        .map(|(i, _)| i)
        .collect();
    if candidates.is_empty() {
        return;
    }
    scan.push_event(
        host.now(),
        "investigation",
        &format!(
            "Runtime validation: probing authorized target {} for {} finding(s)",
            origin,
            candidates.len()
        ),
    );
    for index in candidates {
        if host.cancelled() {
            return;
        }
        for probe_path in runtime_probe_paths(&scan.findings[index]) {
            if host.cancelled() {
                return;
            }
            let url = format!("{origin}{probe_path}");
            let call = ToolCall {
                tool: ToolKind::SendAuthorizedLocalRequest,
                argument: url,
                at: host.now(),
            };
            let allowed = scope_allows_target(host, &target, &call);
            let response = if allowed {
                host.send_authorized_local_response("GET", &probe_path)
            } else {
                None
            };
            let audit_detail = response
                .as_ref()
                .map(|value| format!("status={} body={}", value.status, short(&value.body)))
                .unwrap_or_else(|| "refused or no response".to_string());
            audit.record(&call, allowed, response.is_some(), &audit_detail);
            if let Some(response) = response {
                scan.routes_tested = scan.routes_tested.saturating_add(1);
                let evidence = super::scan::Evidence {
                    kind: "runtime".to_string(),
                    source: format!("{} {}", response.method, response.path),
                    detail: crate::credentials::redact(&format!(
                        "status={} observed={} elapsed_ms={} headers={}",
                        response.status,
                        short(&response.body),
                        response.elapsed_ms,
                        response.headers.len()
                    )),
                    at: host.now(),
                };
                scan.findings[index].evidence.push(evidence);
                state.surface.mark_runtime_validated(
                    &state
                        .surface
                        .nodes
                        .iter()
                        .find(|n| n.kind == super::surface::SurfaceKind::Api)
                        .map(|n| n.id.clone())
                        .unwrap_or_else(|| "surface-001".to_string()),
                );
                scan.push_event(
                    host.now(),
                    "investigation",
                    &format!(
                        "Runtime evidence captured for {} on {}",
                        short(&scan.findings[index].title),
                        probe_path
                    ),
                );
            }
        }
    }
}

fn runtime_probe_paths(finding: &super::scan::Finding) -> Vec<String> {
    let mut paths = ["/", "/health", "/api/health", "/api/status"]
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    for evidence in &finding.evidence {
        let source = evidence.source.trim();
        if let Some(path) = source
            .split_whitespace()
            .find(|part| part.starts_with('/') && !part.starts_with("//"))
        {
            if path.len() <= 160 && !path.contains(['\\', '"', '\'']) {
                paths.push(path.to_string());
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths.truncate(6);
    paths
}

/// Publishes the live investigation state with its current audit log. Keeping
/// this on the scan record makes the existing Tauri scan-update event stream
/// sufficient for the UI; no polling or second persistence channel is needed.
fn emit_progress(
    scan: &mut ScanRecord,
    state: &mut InvestigationState,
    audit: &ToolAuditLog,
    host: &dyn ScanHost,
) {
    state.audit = audit.clone();
    scan.investigation = Some(state.clone());
    host.emit(scan);
}

/// Whether a runtime probe is inside the authorized target. Re-checks the
/// URL against the target so a probe can never be aimed elsewhere.
fn scope_allows_target(_host: &dyn ScanHost, target: &AuthorizedTarget, call: &ToolCall) -> bool {
    let scope = ToolScope {
        project_root: std::path::PathBuf::new(),
        authorized_target: Some(target.clone()),
    };
    scope.allows(call) && scope.url_in_scope(&call.argument)
}

fn finding_is_in_scope(
    finding: &super::scan::Finding,
    host: &dyn ScanHost,
    scope: &ToolScope,
) -> bool {
    let Some(file) = finding.file.as_deref() else {
        // Runtime-only findings may have no source file, but a source claim
        // without a source location is not strong enough to enter the report.
        return finding
            .evidence
            .iter()
            .any(|evidence| evidence.kind.eq_ignore_ascii_case("runtime"));
    };
    scope.path_in_scope(file) && host.read_file(file).is_some()
}

fn short(text: &str) -> String {
    text.chars().take(48).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};
    use crate::proofcheck::scan::{
        FindingStatus, ScanCompletionStatus, ScanStatus, Stage, StageState,
    };
    use std::cell::RefCell;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    use std::time::Duration;

    fn profile() -> ProjectProfile {
        ProjectProfile {
            project_type: ProjectType::WebApp,
            frameworks: vec!["React".into()],
            languages: vec!["TypeScript".into()],
            package_managers: vec!["npm".into()],
            has_backend: true,
            has_frontend: true,
            has_database: true,
            has_api: true,
            has_authentication: true,
            has_ai: false,
            has_containers: false,
            has_infrastructure: false,
            has_mobile: false,
            is_git_repo: true,
            is_empty: false,
            manifests: vec!["package.json".into()],
            evidence: vec![],
            discovery: Default::default(),
        }
    }

    /// A fake host with a small in-memory file tree and canned agent answers.
    struct FakeHost {
        clock: RefCell<u64>,
        files: std::collections::BTreeMap<String, String>,
        /// Queue of agent answers; each investigation consumes one.
        answers: RefCell<Vec<Option<String>>>,
        emits: RefCell<u32>,
        cancelled: bool,
        target: Option<AuthorizedTarget>,
    }

    impl FakeHost {
        fn new() -> Self {
            let files = std::collections::BTreeMap::from([
                (
                    "src/server.ts".to_string(),
                    "app.get('/users', handler);\napp.post('/upload', multer({ dest: '/tmp' }));\n"
                        .to_string(),
                ),
                (
                    "src/db.ts".to_string(),
                    "db.query('SELECT * FROM users WHERE id=' + req.params.id)\n".to_string(),
                ),
                (
                    "src/auth.ts".to_string(),
                    "function auth(req) { return req.headers.authorization; }\n".to_string(),
                ),
                (
                    "src/app.ts".to_string(),
                    "export function render(value: string) { return value; }\n".to_string(),
                ),
            ]);
            Self {
                clock: RefCell::new(0),
                files,
                answers: RefCell::new(vec![]),
                emits: RefCell::new(0),
                cancelled: false,
                target: Some(AuthorizedTarget {
                    scheme: "http".into(),
                    host: "127.0.0.1".into(),
                    port: 3000,
                }),
            }
        }

        fn queue(&self, answer: &str) {
            self.answers.borrow_mut().push(Some(answer.to_string()));
        }
    }

    impl ScanHost for FakeHost {
        fn now(&self) -> u64 {
            let mut c = self.clock.borrow_mut();
            *c += 1;
            *c
        }
        fn cancelled(&self) -> bool {
            self.cancelled
        }
        fn emit(&self, _scan: &ScanRecord) {
            *self.emits.borrow_mut() += 1;
        }
        fn project_dir(&self) -> &std::path::Path {
            std::path::Path::new("/fake/project")
        }
        fn authorized_target(&self) -> Option<AuthorizedTarget> {
            self.target.clone()
        }
        fn source_files(&self, _max: usize) -> Vec<String> {
            self.files.keys().cloned().collect()
        }
        fn read_file(&self, path: &str) -> Option<String> {
            self.files.get(path).cloned()
        }
        fn search_code(&self, _pattern: &str) -> Vec<String> {
            vec!["src/server.ts:2: multer".to_string()]
        }
        fn send_authorized_local_request(&self, _method: &str, _path: &str) -> Option<String> {
            Some("HTTP 200 OK".to_string())
        }
        fn stop_local_target(&self) {}
        fn run_agent(
            &self,
            _prompt: &str,
            _timeout: u64,
        ) -> Result<String, super::super::orchestrator::AgentRunFailure> {
            self.answers
                .borrow_mut()
                .pop()
                .flatten()
                .ok_or(super::super::orchestrator::AgentRunFailure::Unavailable)
        }
        fn run_command(
            &self,
            _p: &str,
            _a: &[String],
            _t: u64,
        ) -> super::super::orchestrator::CommandOutcome {
            super::super::orchestrator::CommandOutcome {
                ran: true,
                code: Some(0),
                signal: None,
                timed_out: false,
                cancelled: false,
                missing_executable: false,
                blocked: false,
                duration_ms: 1,
                stdout: String::new(),
                stderr: String::new(),
            }
        }
        fn scanner_available(&self, _name: &str) -> bool {
            false
        }
        fn run_scanner(
            &self,
            _p: &str,
            _a: &[String],
            _t: u64,
        ) -> super::super::orchestrator::CommandOutcome {
            super::super::orchestrator::CommandOutcome {
                ran: false,
                code: None,
                signal: None,
                timed_out: false,
                cancelled: false,
                missing_executable: false,
                blocked: false,
                duration_ms: 0,
                stdout: String::new(),
                stderr: "scanner unavailable".into(),
            }
        }
        fn context_for(&self, _k: super::super::plan::StageKind) -> String {
            String::new()
        }
        fn source_file_count(&self) -> u32 {
            self.files.len() as u32
        }
        fn git_status(&self) -> Option<String> {
            Some(String::new())
        }
    }

    fn new_scan() -> ScanRecord {
        let profile = profile();
        ScanRecord {
            id: "scan_inv".into(),
            workspace_id: "ws_1".into(),
            number: 1,
            mode: ScanMode::Full,
            status: ScanStatus::Running,
            completion_status: ScanCompletionStatus::CompleteWithLimitations,
            profile,
            started_at: 0,
            finished_at: None,
            stages: vec![Stage {
                id: "investigation".into(),
                label: "Autonomous Investigation".into(),
                state: StageState::Running,
                activity: "Working".into(),
                findings: 0,
            }],
            timeline: vec![],
            findings: vec![],
            command_checks: vec![],
            coverage: vec![],
            breakdown: None,
            summary: None,
            final_review: None,
            agent_runtime: None,
            runtime_target: None,
            runtime_candidates: vec![],
            checks_skipped: vec![],
            tools_unavailable: vec![],
            files_analyzed: 0,
            dependencies_checked: 0,
            routes_tested: 0,
            analysis_symbols: 0,
            analysis_edges: 0,
            repo_dirty_before: false,
            repo_modified: false,
            failure_reason: None,
            investigation: None,
        }
    }

    #[test]
    fn budget_and_coverage_target_follow_mode() {
        assert_eq!(budget_for(ScanMode::Full).max_investigations, 14);
        assert_eq!(budget_for(ScanMode::Standard).max_investigations, 6);
        assert!(coverage_target(ScanMode::Full) > coverage_target(ScanMode::Standard));
    }

    #[test]
    fn the_loop_discovers_surfaces_and_runs_investigations() {
        let host = FakeHost::new();
        host.queue(
            r#"{"conclusion":"rejected","observations":[{"summary":"Auth middleware present","source":"src/auth.ts","surfaceId":"surface-004"}],"findings":[],"newHypotheses":[],"rationale":"Middleware checks tokens before handlers."}"#,
        );
        host.queue(
            r#"{"conclusion":"confirmed","observations":[{"summary":"SQL built by string concat","source":"src/db.ts","surfaceId":"surface-006"}],"findings":[{"code":"sqli","category":"backend","title":"SQL injection","description":"User id concatenated","severity":"high","confidence":85,"file":"src/db.ts","startLine":1,"recommendation":"Use parameters","evidence":[{"kind":"dataflow","source":"src/db.ts:1","detail":"db.query('SELECT * FROM users WHERE id='+id)"}]}],"newHypotheses":[],"rationale":"Query is string-built."}"#,
        );
        let mut scan = new_scan();
        drive(&mut scan, &host);
        // The loop ran and produced findings + a full investigation record.
        assert!(scan.investigation.is_some());
        let inv = scan.investigation.as_ref().unwrap();
        assert!(inv.investigations_run >= 1);
        assert!(!inv.investigations.is_empty());
        assert!(scan
            .findings
            .iter()
            .any(|f| f.code == "sqli" && f.status == FindingStatus::Detected));
        // Stop reason is honest.
        assert!(inv.stop_reason.is_some());
        // Coverage rows include the attack surface.
        assert!(scan
            .coverage
            .iter()
            .any(|row| row.label == "Attack surface"));
    }

    #[test]
    fn a_failed_investigation_does_not_kill_the_scan() {
        // The agent returns garbage the first time, then a valid answer.
        let host = FakeHost::new();
        host.queue("this is not json");
        host.queue(
            r#"{"conclusion":"rejected","observations":[],"findings":[],"newHypotheses":[],"rationale":"Nothing found."}"#,
        );
        let mut scan = new_scan();
        drive(&mut scan, &host);
        let inv = scan.investigation.as_ref().unwrap();
        // The failed investigation is recorded, and the loop continued.
        assert!(inv
            .investigations
            .iter()
            .any(|i| i.outcome == InvestigationOutcome::Failed));
        assert_eq!(scan.status, ScanStatus::Investigating); // loop never panics
        assert!(inv.stop_reason.is_some());
    }

    #[test]
    fn cancellation_stops_the_loop_cleanly() {
        let mut host = FakeHost::new();
        host.cancelled = true;
        let mut scan = new_scan();
        drive(&mut scan, &host);
        let inv = scan.investigation.as_ref().unwrap();
        assert_eq!(inv.stop_reason, Some(StopReason::Cancelled));
    }

    #[test]
    fn empty_project_stops_with_no_new_hypotheses() {
        let mut host = FakeHost::new();
        host.files.clear();
        host.answers.borrow_mut().clear();
        let mut scan = new_scan();
        drive(&mut scan, &host);
        let inv = scan.investigation.as_ref().unwrap();
        assert!(matches!(
            inv.stop_reason,
            Some(StopReason::NoNewHypotheses) | Some(StopReason::CoverageTargetMet)
        ));
    }

    #[test]
    fn tool_audit_log_records_calls() {
        let host = FakeHost::new();
        host.queue(
            r#"{"conclusion":"rejected","observations":[],"findings":[],"newHypotheses":[],"rationale":"ok"}"#,
        );
        let mut scan = new_scan();
        drive(&mut scan, &host);
        let inv = scan.investigation.as_ref().unwrap();
        // Reads and searches were recorded in the audit log.
        assert!(inv.audit.calls.iter().any(|c| c.tool == "read_file"));
        assert!(inv.audit.calls.iter().any(|c| c.tool == "search_code"));
    }

    #[test]
    fn findings_flow_into_the_scan_record_as_detected() {
        let host = FakeHost::new();
        host.queue(
            r#"{"conclusion":"confirmed","observations":[],"findings":[{"code":"xss","category":"frontend","title":"Reflected XSS","description":"raw render","severity":"high","confidence":75,"file":"src/app.ts","recommendation":"escape","evidence":[{"kind":"source","source":"src/app.ts","detail":"innerHTML = q"}]}],"newHypotheses":[],"rationale":"Rendered raw."}"#,
        );
        let mut scan = new_scan();
        drive(&mut scan, &host);
        let xss = scan.findings.iter().find(|f| f.code == "xss").unwrap();
        assert_eq!(xss.status, FindingStatus::Detected);
        assert!(!xss.counts(), "unverified findings must not score");
    }

    /* --- end-to-end against a real vulnerable fixture app --- */

    /// A host whose file tree is a real directory on disk: discovery and the
    /// tool layer operate on the fixture's actual contents, and the runtime
    /// probes answer like a locally launched dev server on the authorized
    /// port. Agent answers are chosen by which hypothesis is under
    /// investigation, so the loop's path is a response to the fixture's
    /// evidence, not a fixed script.
    struct FixtureHost {
        clock: RefCell<u64>,
        root: PathBuf,
        files: std::collections::BTreeMap<String, String>,
        emits: RefCell<u32>,
        cancelled: bool,
        target: Option<AuthorizedTarget>,
    }

    impl FixtureHost {
        fn from_dir(root: &std::path::Path, port: u16) -> Self {
            let mut files = std::collections::BTreeMap::new();
            let mut pending = vec![root.to_path_buf()];
            while let Some(dir) = pending.pop() {
                for entry in std::fs::read_dir(&dir).expect("fixture readable") {
                    let path = entry.expect("fixture entry").path();
                    if path.is_dir() {
                        pending.push(path);
                    } else if let Ok(text) = std::fs::read_to_string(&path) {
                        let rel = path
                            .strip_prefix(root)
                            .expect("entry inside fixture")
                            .to_string_lossy()
                            .into_owned();
                        files.insert(rel, text);
                    }
                }
            }
            Self {
                clock: RefCell::new(0),
                root: root.to_path_buf(),
                files,
                emits: RefCell::new(0),
                cancelled: false,
                target: Some(AuthorizedTarget {
                    scheme: "http".into(),
                    host: "127.0.0.1".into(),
                    port,
                }),
            }
        }

        /// The hypothesis statement the current prompt is about. Everything
        /// after "Hypothesis: " up to the evidence section — matching on the
        /// bare prompt would collide with the file excerpts the context
        /// embeds.
        fn hypothesis_of(prompt: &str) -> String {
            prompt
                .split("Hypothesis: ")
                .nth(1)
                .and_then(|rest| rest.split("\n\nEvidence").next())
                .unwrap_or("")
                .to_string()
        }

        /// The answer the fixture's evidence supports for this hypothesis.
        fn answer_for(prompt: &str) -> Option<String> {
            let statement = Self::hypothesis_of(prompt);
            let answer = if statement.contains("mass assignment") {
                r#"{"conclusion":"confirmed","observations":[{"summary":"The share endpoint merges the raw request body into a server record","source":"src/share.ts","surfaceId":null}],"findings":[{"code":"mass-assignment","category":"backend","title":"Mass assignment in share endpoint","description":"Object.assign copies attacker-controlled request fields onto a server record, so a caller can set privileged fields","severity":"high","confidence":80,"file":"src/share.ts","startLine":3,"recommendation":"Merge only an allowlisted set of fields","evidence":[{"kind":"dataflow","source":"src/share.ts:3","detail":"Object.assign({}, defaults, req.body)"}]}],"newHypotheses":[],"rationale":"The raw body is merged with no field allowlist."}"#
            } else if statement.contains("Authentication logic may be missing") {
                r#"{"conclusion":"confirmed","observations":[{"summary":"Auth only checks that the Authorization header exists, not who sent it","source":"src/auth.ts","surfaceId":null}],"findings":[{"code":"auth-bypass","category":"authentication","title":"Authentication trusts header presence","description":"Any request with a non-empty Authorization header passes as authenticated","severity":"critical","confidence":85,"file":"src/auth.ts","startLine":2,"recommendation":"Verify the token signature and expiry server-side","evidence":[{"kind":"source","source":"src/auth.ts:2","detail":"return req.headers.authorization !== undefined;"}]}],"newHypotheses":[],"rationale":"Presence of a header is not proof of identity."}"#
            } else if statement.contains("Database access may concatenate") {
                r#"{"conclusion":"confirmed","observations":[{"summary":"User id is concatenated into a SQL string","source":"src/db.ts","surfaceId":null}],"findings":[{"code":"sqli","category":"backend","title":"SQL injection in user lookup","description":"req.params.id is concatenated into the query instead of bound","severity":"high","confidence":85,"file":"src/db.ts","startLine":2,"recommendation":"Use bound parameters","evidence":[{"kind":"dataflow","source":"src/db.ts:2","detail":"db.query('SELECT * FROM users WHERE id=' + req.params.id)"}]}],"newHypotheses":[{"statement":"The /share/:token endpoint merges attacker-controlled request fields into a server record via Object.assign — mass assignment may let a caller set privileged fields","surfaceId":"","confidence":70,"severity":"high"}],"rationale":"The id reaches the query unescaped."}"#
            } else if statement.contains("upload") {
                r#"{"conclusion":"confirmed","observations":[{"summary":"Uploads land in /tmp without type or size checks","source":"src/server.ts","surfaceId":null}],"findings":[{"code":"unsafe-upload","category":"backend","title":"Unrestricted file upload","description":"Multer writes any file to /tmp with no type, size or content validation","severity":"high","confidence":80,"file":"src/server.ts","startLine":2,"recommendation":"Validate type and size, store outside the web root with random names","evidence":[{"kind":"config","source":"src/server.ts:2","detail":"app.post('/upload', upload.single('file'))"}]}],"newHypotheses":[],"rationale":"The upload destination is world-writable and unvalidated."}"#
            } else if statement.contains("secret") {
                r#"{"conclusion":"confirmed","observations":[{"summary":"A secret-shaped value is committed to config","source":"src/config.ts","surfaceId":null}],"findings":[{"code":"committed-secret","category":"secret","title":"API key committed to the repository","description":"A value matching a secret pattern is checked in","severity":"medium","confidence":75,"file":"src/config.ts","startLine":1,"recommendation":"Rotate the key and load it from the environment","evidence":[{"kind":"config","source":"src/config.ts:1","detail":"export const API_KEY = 'sk-***'"}]}],"newHypotheses":[],"rationale":"The value sits in a committed file."}"#
            } else {
                r#"{"conclusion":"rejected","observations":[],"findings":[],"newHypotheses":[],"rationale":"No evidence found in the fixture for this claim."}"#
            };
            Some(answer.to_string())
        }
    }

    impl ScanHost for FixtureHost {
        fn now(&self) -> u64 {
            let mut c = self.clock.borrow_mut();
            *c += 1;
            *c
        }
        fn cancelled(&self) -> bool {
            self.cancelled
        }
        fn emit(&self, _scan: &ScanRecord) {
            *self.emits.borrow_mut() += 1;
        }
        fn project_dir(&self) -> &std::path::Path {
            &self.root
        }
        fn authorized_target(&self) -> Option<AuthorizedTarget> {
            self.target.clone()
        }
        fn source_files(&self, _max: usize) -> Vec<String> {
            self.files.keys().cloned().collect()
        }
        fn read_file(&self, path: &str) -> Option<String> {
            self.files.get(path).cloned()
        }
        fn search_code(&self, pattern: &str) -> Vec<String> {
            let needles: Vec<String> = pattern
                .split(',')
                .map(|part| part.trim().to_ascii_lowercase())
                .filter(|part| !part.is_empty())
                .collect();
            if needles.is_empty() {
                return vec![];
            }
            let mut hits = Vec::new();
            for (file, text) in &self.files {
                for (line_index, line) in text.lines().enumerate() {
                    let lower = line.to_ascii_lowercase();
                    if needles.iter().any(|needle| lower.contains(needle)) {
                        hits.push(format!("{file}:{}: {}", line_index + 1, line));
                        if hits.len() >= 20 {
                            return hits;
                        }
                    }
                }
            }
            hits
        }
        fn send_authorized_local_response(
            &self,
            method: &str,
            path: &str,
        ) -> Option<super::super::tools::RuntimeResponse> {
            self.target.as_ref().and_then(|target| {
                super::super::tools::request_authorized_local(target, method, path).ok()
            })
        }
        fn send_authorized_local_request(&self, method: &str, path: &str) -> Option<String> {
            self.send_authorized_local_response(method, path)
                .map(|response| response.body)
        }
        fn stop_local_target(&self) {}
        fn run_agent(
            &self,
            prompt: &str,
            _timeout: u64,
        ) -> Result<String, super::super::orchestrator::AgentRunFailure> {
            Self::answer_for(prompt).ok_or(super::super::orchestrator::AgentRunFailure::Unavailable)
        }
        fn run_command(
            &self,
            _p: &str,
            _a: &[String],
            _t: u64,
        ) -> super::super::orchestrator::CommandOutcome {
            super::super::orchestrator::CommandOutcome {
                ran: true,
                code: Some(0),
                signal: None,
                timed_out: false,
                cancelled: false,
                missing_executable: false,
                blocked: false,
                duration_ms: 1,
                stdout: String::new(),
                stderr: String::new(),
            }
        }
        fn scanner_available(&self, _name: &str) -> bool {
            false
        }
        fn run_scanner(
            &self,
            _p: &str,
            _a: &[String],
            _t: u64,
        ) -> super::super::orchestrator::CommandOutcome {
            super::super::orchestrator::CommandOutcome {
                ran: false,
                code: None,
                signal: None,
                timed_out: false,
                cancelled: false,
                missing_executable: false,
                blocked: false,
                duration_ms: 0,
                stdout: String::new(),
                stderr: "scanner unavailable".into(),
            }
        }
        fn context_for(&self, _k: super::super::plan::StageKind) -> String {
            String::new()
        }
        fn source_file_count(&self) -> u32 {
            self.files.len() as u32
        }
        fn git_status(&self) -> Option<String> {
            Some(String::new())
        }
    }

    #[test]
    fn end_to_end_against_a_vulnerable_fixture_app() {
        use crate::proofcheck::surface::SurfaceKind;
        use crate::testutil::TempDir;

        let dir = TempDir::new("proofcheck-vulnerable-app");
        let root = dir.path();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("package.json"),
            r#"{"name":"vuln-app","dependencies":{"express":"4.19.2","multer":"1.4.4"}}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("src/server.ts"),
            "app.get('/users/:id', getUser);\napp.post('/upload', upload.single('file'));\napp.get('/share/:token', shareByToken);\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/db.ts"),
            "function getUser(req) {\n  return db.query('SELECT * FROM users WHERE id=' + req.params.id);\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/auth.ts"),
            "function requireAuth(req) {\n  return req.headers.authorization !== undefined;\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/share.ts"),
            "function shareByToken(req) {\n  // the share token is the raw object id, guessable by any signed-in user\n  const record = Object.assign({}, defaults, req.body);\n  return record;\n}\n",
        )
        .unwrap();
        std::fs::write(
            root.join("src/config.ts"),
            "export const API_KEY = 'sk-abcdef1234567890';\n",
        )
        .unwrap();

        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind fixture server");
        listener
            .set_nonblocking(true)
            .expect("configure fixture server");
        let port = listener.local_addr().expect("fixture address").port();
        let stopping = Arc::new(AtomicBool::new(false));
        let server_stopping = Arc::clone(&stopping);
        let server = std::thread::spawn(move || {
            while !server_stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut request = [0u8; 2048];
                        let _ = stream.read(&mut request);
                        let body = "controlled-fixture-response";
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nX-Fixture: true\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(), body
                        );
                        let _ = stream.write_all(response.as_bytes());
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        let host = FixtureHost::from_dir(root, port);
        let mut scan = new_scan();
        drive(&mut scan, &host);
        stopping.store(true, Ordering::Relaxed);
        server.join().expect("fixture server join");

        let inv = scan.investigation.as_ref().expect("investigation record");

        // 1. The attack-surface model reflects what the fixture contains —
        //    real files, real signals, not a fixed component list.
        let kinds: Vec<SurfaceKind> = inv.surface.nodes.iter().map(|n| n.kind).collect();
        for expected in [
            SurfaceKind::Api,
            SurfaceKind::Authentication,
            SurfaceKind::Database,
            SurfaceKind::Uploads,
            SurfaceKind::Configuration,
        ] {
            assert!(kinds.contains(&expected), "missing surface {expected:?}");
        }

        // 2. The loop answered the fixture with evidence-backed findings that
        //    point at the real files.
        let sqli = scan
            .findings
            .iter()
            .find(|f| f.code == "sqli")
            .expect("sqli");
        assert_eq!(sqli.file.as_deref(), Some("src/db.ts"));
        assert!(sqli.evidence.iter().any(|e| e.kind == "dataflow"));
        let upload = scan
            .findings
            .iter()
            .find(|f| f.code == "unsafe-upload")
            .expect("unsafe-upload");
        assert_eq!(upload.file.as_deref(), Some("src/server.ts"));
        let auth = scan
            .findings
            .iter()
            .find(|f| f.code == "auth-bypass")
            .expect("auth-bypass");
        assert_eq!(auth.file.as_deref(), Some("src/auth.ts"));

        // 3. The *unusual* issue — mass assignment, which no fixed checklist
        //    names — was discovered through the loop: proposed by one
        //    investigation, branched, investigated, and reported.
        let mass = scan
            .findings
            .iter()
            .find(|f| f.code == "mass-assignment")
            .expect("mass-assignment finding");
        assert_eq!(mass.file.as_deref(), Some("src/share.ts"));
        assert!(inv
            .branches
            .iter()
            .any(|b| b.description.contains("mass assignment")));
        assert!(
            inv.investigations
                .iter()
                .any(|i| i.prompt.contains("mass assignment")),
            "the mass-assignment hypothesis was investigated as its own branch"
        );

        // 4. Findings stayed Detected (evidence gathered, verification still
        //    to come) and serious ones carry runtime evidence from the
        //    authorized target probe.
        assert!(scan
            .findings
            .iter()
            .all(|f| f.status == FindingStatus::Detected));
        assert!(scan
            .findings
            .iter()
            .any(|f| f.evidence.iter().any(|e| e.kind == "runtime")));

        // 5. The loop stopped honestly and reported coverage.
        assert!(inv.stop_reason.is_some());
        assert_ne!(inv.stop_reason, Some(StopReason::Cancelled));
        assert!(scan
            .coverage
            .iter()
            .any(|row| row.label == "Attack surface"));

        // 6. Every tool call stayed inside the authorized boundary.
        assert!(!inv.audit.calls.is_empty());
        assert!(
            inv.audit.calls.iter().all(|call| call.allowed),
            "no tool call escaped the project or the authorized target"
        );
    }
}
