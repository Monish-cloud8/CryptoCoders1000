//! ProofCheck: launch-readiness testing against a real page.
//!
//! A run points a hidden child webview at the target, discovers same-origin
//! pages, and drives a fixed team of testers over them — functional, visual,
//! responsive, accessibility, reliability, technical, performance. Every
//! finding carries evidence captured from the live page: a console line, a
//! failed request's status, measured geometry, an interaction trace. Nothing
//! is inferred by a model and nothing is reported without a record behind it.
//!
//! This module owns the shapes and the pure decisions: spec validation, the
//! severity/penalty arithmetic, deduplication, scoring, the verdict rules and
//! the assembled production review. The webview driving lives in
//! [`engine`], and everything that touches the workspace file or spawns a
//! thread lives in `lib.rs` — the same split every other feature keeps.

use serde::{Deserialize, Serialize};

pub mod engine;

// ProofCheck 2.0: project-directory scanning. The URL-webview run above stays
// as the live frontend/runtime evidence capture; these modules add discovery,
// the security knowledge engine, scanner adapters, and the project-scan model.
//
// The autonomous adversarial investigation (ProofCheck's transformation from
// a fixed checklist into an evidence-driven investigation engine) lives in
// `surface`, `hypothesis`, `investigation`, `tools` and `adversary`.
pub mod adversary;
pub mod agents;
pub mod analysis;
#[cfg(test)]
pub mod benchmark;
pub mod detectors;
pub mod discovery;
pub mod hypothesis;
pub mod investigation;
pub mod knowledge;
pub mod orchestrator;
pub mod plan;
pub mod scan;
pub mod scanners;
pub mod surface;
pub mod tauri_analyzer;
pub mod tools;
pub mod web_rules;
pub mod workspace;

/// Terminal runs kept per target origin. History beyond this is dropped
/// oldest first; a live run is never dropped.
pub const RUN_HISTORY: usize = 50;
/// The most findings one run may retain. Beyond this the run records that the
/// remainder was dropped rather than pretending the page was cleaner.
pub const MAX_FINDINGS: usize = 200;
/// Evidence text is a tail, not a transcript.
pub const MAX_EVIDENCE_CHARS: usize = 1_200;
pub const MAX_EVIDENCE_PER_FINDING: usize = 4;
pub const MAX_TIMELINE_EVENTS: usize = 160;
pub const MAX_TESTED_PATHS: usize = 80;
const MAX_SCOPE_PATHS: usize = 20;
const MAX_PATH_CHARS: usize = 200;

/// How deep each preset goes. These are ceilings, not promises: coverage is
/// reported from what actually ran.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProofCheckPreset {
    /// Fast smoke test of critical functionality.
    Quick,
    /// The default: functionality, UX, responsive, accessibility, reliability,
    /// console errors, and the major edge cases.
    #[default]
    Standard,
    /// The most thorough mode, meant for the moment before a deploy.
    LaunchAudit,
}

impl ProofCheckPreset {
    pub fn default_max_pages(self) -> u32 {
        match self {
            ProofCheckPreset::Quick => 5,
            ProofCheckPreset::Standard => 15,
            ProofCheckPreset::LaunchAudit => 40,
        }
    }
    pub fn default_max_duration_ms(self) -> u64 {
        match self {
            ProofCheckPreset::Quick => 2 * 60 * 1000,
            ProofCheckPreset::Standard => 6 * 60 * 1000,
            ProofCheckPreset::LaunchAudit => 15 * 60 * 1000,
        }
    }
    /// Quick runs a reduced team; the record still lists every role so the
    /// report can say which testers did not run, rather than omitting them.
    pub fn runs_role(self, role: TesterRole) -> bool {
        match self {
            ProofCheckPreset::Quick => matches!(
                role,
                TesterRole::Functional | TesterRole::Technical | TesterRole::Reviewer
            ),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProofCheckTargetType {
    Url,
    Localhost,
    Project,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProofCheckRunStatus {
    /// The webview is being prepared. Nothing has been tested.
    Preparing,
    /// Same-origin pages are being discovered from the start URL.
    Discovering,
    /// Testers are executing against real pages.
    Testing,
    /// All testing is done; the reviewer is deduplicating and scoring.
    Reviewing,
    /// The run finished and carries a verdict — which may be Inconclusive.
    Complete,
    /// The engine itself failed before a verdict could honestly be formed.
    Failed,
    Cancelled,
}

impl ProofCheckRunStatus {
    pub fn is_live(self) -> bool {
        matches!(
            self,
            ProofCheckRunStatus::Preparing
                | ProofCheckRunStatus::Discovering
                | ProofCheckRunStatus::Testing
                | ProofCheckRunStatus::Reviewing
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Critical,
    Major,
    Minor,
    Suggestion,
}

/// Confirmed findings have captured evidence. A suspicion the checks could
/// not confirm is `NeedsReview` and never moves the score.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum FindingStatus {
    Confirmed,
    NeedsReview,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Functionality,
    Reliability,
    UiUx,
    Responsive,
    Accessibility,
    Performance,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::Functionality,
        Category::Reliability,
        Category::UiUx,
        Category::Responsive,
        Category::Accessibility,
        Category::Performance,
    ];

    /// The category's share of the overall score, in percent. Fixed and
    /// stored with every breakdown so a report explains itself.
    pub fn weight_pct(self) -> u32 {
        match self {
            Category::Functionality => 30,
            Category::Reliability => 20,
            Category::UiUx => 15,
            Category::Responsive => 10,
            Category::Accessibility => 10,
            Category::Performance => 15,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TesterRole {
    Functional,
    Visual,
    Responsive,
    Accessibility,
    Reliability,
    Technical,
    Performance,
    Reviewer,
}

impl TesterRole {
    pub const ALL: [TesterRole; 8] = [
        TesterRole::Functional,
        TesterRole::Visual,
        TesterRole::Responsive,
        TesterRole::Accessibility,
        TesterRole::Reliability,
        TesterRole::Technical,
        TesterRole::Performance,
        TesterRole::Reviewer,
    ];
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AgentState {
    Waiting,
    Running,
    Complete,
    /// The tester could not finish. Its ground is untested, not passed.
    Failed,
    /// The preset or the time budget left this tester out.
    Skipped,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    ReadyToShip,
    ReadyWithWarnings,
    NotReady,
    Inconclusive,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

/// What the renderer may ask for. Ids, timestamps, numbering and everything
/// derived are Rust's to assign. Credentials ride here for the run only —
/// they are handed to the engine's memory and never written to any record.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckSpec {
    pub target_url: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub preset: ProofCheckPreset,
    #[serde(default)]
    pub max_pages: Option<u32>,
    #[serde(default)]
    pub max_duration_ms: Option<u64>,
    #[serde(default)]
    pub priority_paths: Vec<String>,
    #[serde(default)]
    pub ignore_paths: Vec<String>,
    /// Off by default: controls whose visible text names a destructive act —
    /// delete, purchase, send — are never clicked, and no form is submitted
    /// on a non-localhost target.
    #[serde(default)]
    pub allow_destructive: bool,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckAgent {
    pub role: TesterRole,
    pub state: AgentState,
    /// One concise operational line — "Testing forms on /checkout" — never
    /// model prose.
    pub activity: String,
    pub findings: u32,
    pub checks_completed: u32,
}

/// One captured record backing a finding. `detail` is bounded and redacted
/// at capture — a page's console output is exactly where a token turns up.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckEvidence {
    /// `console` | `network` | `http` | `dom` | `interaction` | `measurement`
    pub kind: String,
    pub at: u64,
    pub page: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckFinding {
    /// Assigned by the reviewer in discovery order: `BUG-001`, `BUG-002`, …
    pub id: String,
    /// The stable check that produced this — `console-error`,
    /// `horizontal-overflow`, `broken-link` — used to deduplicate across
    /// pages and to match findings between runs of the same target.
    pub code: String,
    pub title: String,
    pub severity: Severity,
    pub category: Category,
    pub status: FindingStatus,
    pub confidence: Confidence,
    /// The first page it was seen on, as a path.
    pub page: String,
    pub pages_affected: Vec<String>,
    pub detected_by: TesterRole,
    pub expected: String,
    pub actual: String,
    pub impact: String,
    #[serde(default)]
    pub reproduction: Vec<String>,
    /// Present only when the evidence supports a concrete direction. Never a
    /// guessed code-level cause.
    #[serde(default)]
    pub suggested_fix: Option<String>,
    pub evidence: Vec<ProofCheckEvidence>,
    pub discovered_at: u64,
}

/// One penalty applied to one category, kept so "Why this score?" can show
/// the arithmetic instead of asserting it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PenaltyEntry {
    pub finding_id: String,
    pub category: Category,
    pub severity: Severity,
    pub base: f64,
    /// The breadth multiplier from how many tested pages the finding touched.
    pub breadth: f64,
    /// `base × breadth`, clamped into the severity's documented range.
    pub penalty: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CategoryScore {
    pub category: Category,
    /// `None` when the category was not evaluated. A skipped tester never
    /// counts as 100.
    pub score: Option<u32>,
    pub weight_pct: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScoreBreakdown {
    /// Every category starts here before penalties.
    pub start: u32,
    pub penalties: Vec<PenaltyEntry>,
    pub categories: Vec<CategoryScore>,
    /// Weighted mean of the evaluated categories, weights renormalised over
    /// what actually ran.
    pub overall: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProductionReview {
    pub verdict: Verdict,
    pub reason: String,
    pub works: Vec<String>,
    pub failed: Vec<String>,
    #[serde(default)]
    pub biggest_risk: Option<String>,
    pub before_shipping: Vec<String>,
    pub confidence: Confidence,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckTimelineEvent {
    pub at: u64,
    /// A fixed vocabulary — `started`, `target`, `discovery`, `agent`,
    /// `viewport`, `auth`, `finding`, `limit`, `review`, `finished` — never
    /// prose.
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheckRunRecord {
    pub id: String,
    /// Per-origin sequence — "ProofCheck #14" — so history reads in order.
    pub number: u32,
    #[serde(default)]
    pub project_id: Option<String>,
    pub target_url: String,
    /// scheme://host:port, the crawl boundary. Nothing outside it is fetched.
    pub target_origin: String,
    pub target_type: ProofCheckTargetType,
    pub preset: ProofCheckPreset,
    pub status: ProofCheckRunStatus,
    pub started_at: u64,
    #[serde(default)]
    pub finished_at: Option<u64>,
    pub max_pages: u32,
    pub max_duration_ms: u64,
    #[serde(default)]
    pub priority_paths: Vec<String>,
    #[serde(default)]
    pub ignore_paths: Vec<String>,
    pub allow_destructive: bool,
    /// Whether credentials were supplied for this run. The credentials
    /// themselves are never stored.
    pub auth_provided: bool,
    /// The product's entry point demanded a sign-in the run never got past.
    /// Whatever the product does behind it was never reached, so the verdict
    /// is Inconclusive rather than a readiness claim about a login screen.
    #[serde(default)]
    pub auth_blocked: bool,
    pub agents: Vec<ProofCheckAgent>,
    pub timeline: Vec<ProofCheckTimelineEvent>,
    pub findings: Vec<ProofCheckFinding>,
    pub pages_discovered: u32,
    pub pages_tested: u32,
    #[serde(default)]
    pub tested_paths: Vec<String>,
    pub checks_completed: u32,
    pub checks_skipped: u32,
    /// Multi-step interaction sequences actually driven — a form filled and
    /// submitted, a login attempt, a navigate-and-return.
    pub flows_tested: u32,
    #[serde(default)]
    pub coverage_pct: Option<u32>,
    #[serde(default)]
    pub confidence: Option<Confidence>,
    #[serde(default)]
    pub score: Option<u32>,
    #[serde(default)]
    pub breakdown: Option<ScoreBreakdown>,
    #[serde(default)]
    pub verdict: Option<Verdict>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub production_review: Option<ProductionReview>,
    #[serde(default)]
    pub failure_reason: Option<String>,
}

impl ProofCheckRunRecord {
    pub fn push_event(&mut self, at: u64, kind: &str, message: &str, detail: Option<String>) {
        if self.timeline.len() >= MAX_TIMELINE_EVENTS {
            return;
        }
        self.timeline.push(ProofCheckTimelineEvent {
            at,
            kind: kind.to_string(),
            message: crate::credentials::redact(message),
            detail: detail.map(|text| crate::credentials::redact(&text)),
        });
    }

    pub fn agent_mut(&mut self, role: TesterRole) -> Option<&mut ProofCheckAgent> {
        self.agents.iter_mut().find(|agent| agent.role == role)
    }

    pub fn confirmed(&self, severity: Severity) -> usize {
        self.findings
            .iter()
            .filter(|finding| {
                finding.status == FindingStatus::Confirmed && finding.severity == severity
            })
            .count()
    }
}

/* --- validation --- */

/// Checks a spec and returns the `Preparing` record it would create. `now`,
/// `id` and `number` come from the caller so this stays a pure function.
/// Credentials are read off the spec by the caller; the record only keeps
/// whether they existed.
pub fn validate_spec(
    spec: &ProofCheckSpec,
    id: String,
    number: u32,
    now: u64,
) -> Result<ProofCheckRunRecord, String> {
    let target_url = crate::browser::validate_url(&spec.target_url)?;
    let origin =
        origin_of(&target_url).ok_or_else(|| "That address has no readable origin.".to_string())?;

    let scope_paths = |paths: &[String], what: &str| -> Result<Vec<String>, String> {
        if paths.len() > MAX_SCOPE_PATHS {
            return Err(format!("At most {MAX_SCOPE_PATHS} {what} paths."));
        }
        paths
            .iter()
            .map(|path| {
                let trimmed = path.trim();
                if !trimmed.starts_with('/') || trimmed.chars().count() > MAX_PATH_CHARS {
                    return Err(format!(
                        "{what} paths are project-relative: they start with / and stay short."
                    ));
                }
                Ok(trimmed.to_string())
            })
            .collect()
    };
    let priority_paths = scope_paths(&spec.priority_paths, "priority")?;
    let ignore_paths = scope_paths(&spec.ignore_paths, "ignored")?;

    let target_type = if spec.project_id.is_some() {
        ProofCheckTargetType::Project
    } else if is_local_origin(&origin) {
        ProofCheckTargetType::Localhost
    } else {
        ProofCheckTargetType::Url
    };

    Ok(ProofCheckRunRecord {
        id,
        number,
        project_id: spec.project_id.clone(),
        target_url,
        target_origin: origin,
        target_type,
        preset: spec.preset,
        status: ProofCheckRunStatus::Preparing,
        started_at: now,
        finished_at: None,
        max_pages: spec
            .max_pages
            .unwrap_or_else(|| spec.preset.default_max_pages())
            .clamp(1, 60),
        max_duration_ms: spec
            .max_duration_ms
            .unwrap_or_else(|| spec.preset.default_max_duration_ms())
            .clamp(30_000, 30 * 60 * 1000),
        priority_paths,
        ignore_paths,
        allow_destructive: spec.allow_destructive,
        auth_provided: spec
            .password
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty()),
        auth_blocked: false,
        agents: TesterRole::ALL
            .iter()
            .map(|role| ProofCheckAgent {
                role: *role,
                state: if spec.preset.runs_role(*role) {
                    AgentState::Waiting
                } else {
                    AgentState::Skipped
                },
                activity: if spec.preset.runs_role(*role) {
                    "Waiting".to_string()
                } else {
                    "Not part of this preset".to_string()
                },
                findings: 0,
                checks_completed: 0,
            })
            .collect(),
        timeline: Vec::new(),
        findings: Vec::new(),
        pages_discovered: 0,
        pages_tested: 0,
        tested_paths: Vec::new(),
        checks_completed: 0,
        checks_skipped: 0,
        flows_tested: 0,
        coverage_pct: None,
        confidence: None,
        score: None,
        breakdown: None,
        verdict: None,
        summary: None,
        production_review: None,
        failure_reason: None,
    })
}

/// `scheme://host[:port]` of a validated URL, lowercased. The crawl boundary.
pub fn origin_of(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let origin = match parsed.port() {
        Some(port) => format!("{}://{}:{}", parsed.scheme(), host, port),
        None => format!("{}://{}", parsed.scheme(), host),
    };
    Some(origin.to_ascii_lowercase())
}

pub fn is_local_origin(origin: &str) -> bool {
    let host = origin
        .split("://")
        .nth(1)
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "0.0.0.0")
}

/// Whether a discovered link stays inside the run's boundary. Anything
/// outside the target origin is never fetched, however it was linked.
pub fn in_scope(url: &str, origin: &str, ignore_paths: &[String]) -> bool {
    let Some(link_origin) = origin_of(url) else {
        return false;
    };
    if link_origin != origin {
        return false;
    }
    let path = tauri::Url::parse(url)
        .map(|parsed| parsed.path().to_string())
        .unwrap_or_default();
    !ignore_paths
        .iter()
        .any(|ignored| path == *ignored || path.starts_with(&format!("{ignored}/")))
}

/* --- scoring --- */

fn severity_base(severity: Severity) -> f64 {
    match severity {
        Severity::Critical => 25.0,
        Severity::Major => 10.0,
        Severity::Minor => 3.0,
        Severity::Suggestion => 0.5,
    }
}

/// The severity's documented penalty range. The clamp is what keeps one
/// formula inside the model the report promises.
fn severity_range(severity: Severity) -> (f64, f64) {
    match severity {
        Severity::Critical => (20.0, 35.0),
        Severity::Major => (7.0, 15.0),
        Severity::Minor => (1.0, 5.0),
        Severity::Suggestion => (0.0, 1.0),
    }
}

/// Deterministic and explainable: every category starts at 100, each
/// confirmed finding subtracts `base × breadth` clamped into its severity's
/// range, categories floor at 0, and the overall score is the weighted mean
/// of the categories that were actually evaluated — a skipped tester's
/// category is excluded and its weight renormalised, never counted as 100.
pub fn score(findings: &[ProofCheckFinding], evaluated: &[Category]) -> ScoreBreakdown {
    let mut penalties: Vec<PenaltyEntry> = Vec::new();
    for finding in findings {
        if finding.status != FindingStatus::Confirmed {
            continue;
        }
        let base = severity_base(finding.severity);
        let breadth = 1.0 + 0.15 * (finding.pages_affected.len().saturating_sub(1)).min(3) as f64;
        let (floor, ceiling) = severity_range(finding.severity);
        penalties.push(PenaltyEntry {
            finding_id: finding.id.clone(),
            category: finding.category,
            severity: finding.severity,
            base,
            breadth,
            penalty: (base * breadth).clamp(floor, ceiling),
        });
    }

    let categories: Vec<CategoryScore> = Category::ALL
        .iter()
        .map(|category| {
            let score = evaluated.contains(category).then(|| {
                let spent: f64 = penalties
                    .iter()
                    .filter(|entry| entry.category == *category)
                    .map(|entry| entry.penalty)
                    .sum();
                (100.0 - spent).max(0.0).round() as u32
            });
            CategoryScore {
                category: *category,
                score,
                weight_pct: category.weight_pct(),
            }
        })
        .collect();

    let weight_total: f64 = categories
        .iter()
        .filter(|entry| entry.score.is_some())
        .map(|entry| f64::from(entry.weight_pct))
        .sum();
    let overall = if weight_total > 0.0 {
        let weighted: f64 = categories
            .iter()
            .filter_map(|entry| {
                entry
                    .score
                    .map(|score| f64::from(score) * f64::from(entry.weight_pct))
            })
            .sum();
        (weighted / weight_total).round() as u32
    } else {
        0
    };

    ScoreBreakdown {
        start: 100,
        penalties,
        categories,
        overall,
    }
}

/* --- coverage, confidence, verdict --- */

pub fn coverage_pct(pages_tested: u32, pages_discovered: u32) -> Option<u32> {
    if pages_discovered == 0 {
        return None;
    }
    Some(((f64::from(pages_tested) / f64::from(pages_discovered)) * 100.0).round() as u32)
}

/// Confidence starts high and only ever drops: thin coverage, a tester that
/// failed or could not run the work its preset intended, or a login wall the
/// run never got past. Skipped work reduces confidence — it never counts as
/// passed.
pub fn confidence(
    coverage_pct: Option<u32>,
    agents: &[ProofCheckAgent],
    preset: ProofCheckPreset,
    auth_blocked: bool,
) -> Confidence {
    let mut level = Confidence::High;
    let drop = |level: &mut Confidence| {
        *level = match level {
            Confidence::High => Confidence::Medium,
            _ => Confidence::Low,
        }
    };
    match coverage_pct {
        Some(pct) if pct < 40 => {
            drop(&mut level);
            drop(&mut level);
        }
        Some(pct) if pct < 70 => drop(&mut level),
        None => drop(&mut level),
        _ => {}
    }
    // A tester the preset asked for that did not finish leaves ground
    // untested. A tester the preset never wanted is a narrower run, not a
    // failed one, and is accounted for by the preset itself.
    if agents.iter().any(|agent| {
        agent.role != TesterRole::Reviewer
            && preset.runs_role(agent.role)
            && matches!(agent.state, AgentState::Failed | AgentState::Skipped)
    }) {
        drop(&mut level);
    }
    // A narrower preset is a less complete answer, and says so.
    if preset == ProofCheckPreset::Quick {
        drop(&mut level);
    }
    if auth_blocked {
        drop(&mut level);
    }
    level
}

/// The verdict rules, exactly:
///
/// - `Inconclusive` — nothing was tested, the functional tester never
///   completed, coverage stayed under 25%, or the product's entry point is a
///   login wall the run never got past. Not being able to test something
///   never makes it ready.
/// - `NotReady` — any confirmed Critical finding, or five or more confirmed
///   Majors.
/// - `ReadyWithWarnings` — no Criticals, but at least one confirmed Major.
/// - `ReadyToShip` — no confirmed Criticals or Majors in the completed tests.
pub fn verdict(
    criticals: usize,
    majors: usize,
    coverage_pct: Option<u32>,
    pages_tested: u32,
    functional_completed: bool,
    auth_blocked: bool,
) -> Verdict {
    if pages_tested == 0 || !functional_completed || coverage_pct.unwrap_or(0) < 25 {
        return Verdict::Inconclusive;
    }
    // The front door demanded a sign-in that never happened, so whatever the
    // product actually does was never reached.
    if auth_blocked {
        return Verdict::Inconclusive;
    }
    if criticals > 0 || majors >= 5 {
        return Verdict::NotReady;
    }
    if majors > 0 {
        return Verdict::ReadyWithWarnings;
    }
    Verdict::ReadyToShip
}

/* --- the reviewer --- */

/// Merges findings produced by the same check across pages into one finding
/// listing every affected page, keeping the earliest discovery and the
/// strongest severity. Deduplication is by `(code, category)` — the stable
/// check identity — never by prose.
pub fn dedupe(findings: Vec<ProofCheckFinding>) -> Vec<ProofCheckFinding> {
    let mut merged: Vec<ProofCheckFinding> = Vec::new();
    for finding in findings {
        match merged.iter_mut().find(|existing| {
            existing.code == finding.code
                && existing.category == finding.category
                && existing.severity == finding.severity
        }) {
            Some(existing) => {
                for page in &finding.pages_affected {
                    if !existing.pages_affected.contains(page)
                        && existing.pages_affected.len() < MAX_TESTED_PATHS
                    {
                        existing.pages_affected.push(page.clone());
                    }
                }
                for item in finding.evidence {
                    if existing.evidence.len() < MAX_EVIDENCE_PER_FINDING {
                        existing.evidence.push(item);
                    }
                }
                existing.discovered_at = existing.discovered_at.min(finding.discovered_at);
            }
            None => merged.push(finding),
        }
    }
    merged
}

/// Closes out runs the previous process abandoned, and reports how many.
///
/// FlagForge AI exiting mid-run leaves a record that says `Testing` forever.
/// A run with no terminal state is the one outcome this feature is not
/// allowed to produce, so startup ends them as failed — findings collected
/// before the stop are kept, and no score or verdict is invented for tests
/// that never finished.
pub fn abandon_live_runs(runs: &mut [ProofCheckRunRecord], now: u64) -> usize {
    let mut closed = 0;
    for run in runs.iter_mut().filter(|run| run.status.is_live()) {
        run.status = ProofCheckRunStatus::Failed;
        run.finished_at = Some(now);
        run.failure_reason = Some(
            "FlagForge AI stopped while this run was executing, so it ends here rather than pretending to continue."
                .to_string(),
        );
        finalize_findings(run);
        closed += 1;
    }
    closed
}

/// Merges duplicate findings and numbers what is left, severest first.
///
/// Separate from [`review`] because a cancelled run still has to hand the UI
/// findings it can identify: an unnumbered finding has no stable key to
/// expand, select, or hand to ProofSwarm.
pub fn finalize_findings(run: &mut ProofCheckRunRecord) {
    let mut findings = dedupe(std::mem::take(&mut run.findings));
    findings.sort_by_key(|finding| (finding.severity, finding.discovered_at));
    for (index, finding) in findings.iter_mut().enumerate() {
        finding.id = format!("BUG-{:03}", index + 1);
    }
    run.findings = findings;
}

/// The Launch Reviewer. It invents nothing: it deduplicates what the testers
/// recorded, assigns ids, computes the score from the penalty model, applies
/// the verdict rules, and writes the review from the numbers it just
/// computed. Called once, after all testing has finished.
pub fn review(run: &mut ProofCheckRunRecord, now: u64) {
    finalize_findings(run);

    let evaluated: Vec<Category> = evaluated_categories(&run.agents);
    let breakdown = score(&run.findings, &evaluated);
    let criticals = run.confirmed(Severity::Critical);
    let majors = run.confirmed(Severity::Major);
    run.coverage_pct = coverage_pct(run.pages_tested, run.pages_discovered);

    let level = confidence(run.coverage_pct, &run.agents, run.preset, run.auth_blocked);
    let functional_completed = run
        .agents
        .iter()
        .any(|agent| agent.role == TesterRole::Functional && agent.state == AgentState::Complete);
    let verdict = verdict(
        criticals,
        majors,
        run.coverage_pct,
        run.pages_tested,
        functional_completed,
        run.auth_blocked,
    );

    run.summary = Some(summary(run, verdict, criticals, majors));
    run.production_review = Some(production_review(run, verdict, level, criticals, majors));
    run.score = Some(breakdown.overall);
    run.breakdown = Some(breakdown);
    run.confidence = Some(level);
    run.verdict = Some(verdict);
    if let Some(agent) = run.agent_mut(TesterRole::Reviewer) {
        agent.state = AgentState::Complete;
        agent.activity = "Review complete".to_string();
    }
    run.push_event(now, "review", "Findings reviewed, score computed", None);
}

fn evaluated_categories(agents: &[ProofCheckAgent]) -> Vec<Category> {
    let completed = |role: TesterRole| {
        agents
            .iter()
            .any(|agent| agent.role == role && agent.state == AgentState::Complete)
    };
    let mut evaluated = Vec::new();
    if completed(TesterRole::Functional) {
        evaluated.push(Category::Functionality);
    }
    if completed(TesterRole::Reliability) || completed(TesterRole::Technical) {
        evaluated.push(Category::Reliability);
    }
    if completed(TesterRole::Visual) {
        evaluated.push(Category::UiUx);
    }
    if completed(TesterRole::Responsive) {
        evaluated.push(Category::Responsive);
    }
    if completed(TesterRole::Accessibility) {
        evaluated.push(Category::Accessibility);
    }
    if completed(TesterRole::Performance) {
        evaluated.push(Category::Performance);
    }
    evaluated
}

fn verdict_phrase(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::ReadyToShip => "READY TO SHIP",
        Verdict::ReadyWithWarnings => "READY WITH WARNINGS",
        Verdict::NotReady => "NOT READY",
        Verdict::Inconclusive => "INCONCLUSIVE",
    }
}

/// The executive summary, from numbers that actually occurred. It never
/// claims zero bugs — the strongest statement it makes is that no
/// release-blocking issues were discovered during the completed tests.
fn summary(run: &ProofCheckRunRecord, verdict: Verdict, criticals: usize, majors: usize) -> String {
    let mut text = format!(
        "ProofCheck completed {} checks across {} page{}",
        run.checks_completed,
        run.pages_tested,
        if run.pages_tested == 1 { "" } else { "s" },
    );
    if run.flows_tested > 0 {
        text.push_str(&format!(
            " and {} interaction flow{}",
            run.flows_tested,
            if run.flows_tested == 1 { "" } else { "s" }
        ));
    }
    text.push_str(". ");
    if criticals > 0 {
        text.push_str(&format!(
            "{criticals} critical release blocker{} {} found. ",
            if criticals == 1 { "" } else { "s" },
            if criticals == 1 { "was" } else { "were" },
        ));
    } else if verdict == Verdict::NotReady {
        // No criticals, yet not ready: the volume of majors is what blocks.
        // Saying "no release blockers" here would contradict the verdict.
        text.push_str("No single critical blocker was found, but the volume of confirmed major issues blocks a launch. ");
    } else {
        text.push_str("No release-blocking issues were discovered during the completed tests. ");
    }
    if majors > 0 {
        text.push_str(&format!(
            "{majors} major issue{} remain{}. ",
            if majors == 1 { "" } else { "s" },
            if majors == 1 { "s" } else { "" },
        ));
    }
    if run.checks_skipped > 0 {
        text.push_str(&format!(
            "{} check{} could not be completed and {} not counted as passed. ",
            run.checks_skipped,
            if run.checks_skipped == 1 { "" } else { "s" },
            if run.checks_skipped == 1 { "is" } else { "are" },
        ));
    }
    text.push_str(&format!(
        "Based on the completed coverage, this build is {}.",
        verdict_phrase(verdict)
    ));
    text
}

fn production_review(
    run: &ProofCheckRunRecord,
    verdict: Verdict,
    confidence: Confidence,
    criticals: usize,
    majors: usize,
) -> ProductionReview {
    let mut works: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    for agent in &run.agents {
        if agent.role == TesterRole::Reviewer {
            continue;
        }
        match agent.state {
            AgentState::Complete if agent.findings == 0 => works.push(format!(
                "{} checks completed without confirmed issues",
                role_label(agent.role)
            )),
            AgentState::Failed => {
                failed.push(format!("{} could not finish", role_label(agent.role)))
            }
            AgentState::Skipped => failed.push(format!("{} did not run", role_label(agent.role))),
            _ => {}
        }
    }
    let mut blockers: Vec<&ProofCheckFinding> = run
        .findings
        .iter()
        .filter(|finding| {
            finding.status == FindingStatus::Confirmed
                && matches!(finding.severity, Severity::Critical | Severity::Major)
        })
        .collect();
    blockers.sort_by_key(|finding| finding.severity);
    for blocker in &blockers {
        failed.push(format!("{} ({})", blocker.title, blocker.page));
    }

    let reason = match verdict {
        Verdict::ReadyToShip => {
            "No release-blocking issues were discovered during the completed test suite."
                .to_string()
        }
        Verdict::ReadyWithWarnings => format!(
            "No confirmed critical blockers, but {majors} major issue{} should be resolved before a full production launch.",
            if majors == 1 { "" } else { "s" },
        ),
        Verdict::NotReady if criticals > 0 => format!(
            "{criticals} confirmed critical issue{} and {majors} major issue{} make a production launch risky.",
            if criticals == 1 { "" } else { "s" },
            if majors == 1 { "" } else { "s" },
        ),
        Verdict::NotReady => format!(
            "{majors} confirmed major issues make a production launch risky.",
        ),
        Verdict::Inconclusive => {
            "ProofCheck could not test enough of the product to make a reliable production-readiness decision."
                .to_string()
        }
    };

    ProductionReview {
        verdict,
        reason,
        works,
        biggest_risk: blockers.first().map(|finding| finding.title.clone()),
        before_shipping: blockers
            .iter()
            .take(5)
            .map(|finding| {
                finding
                    .suggested_fix
                    .clone()
                    .unwrap_or_else(|| format!("Fix: {}", finding.title))
            })
            .chain(if blockers.is_empty() {
                Vec::new()
            } else {
                vec!["Re-run ProofCheck and confirm the affected tests pass".to_string()]
            })
            .collect(),
        failed,
        confidence,
    }
}

pub fn role_label(role: TesterRole) -> &'static str {
    match role {
        TesterRole::Functional => "Functional Tester",
        TesterRole::Visual => "Visual Tester",
        TesterRole::Responsive => "Responsive Tester",
        TesterRole::Accessibility => "Accessibility Tester",
        TesterRole::Reliability => "Reliability Tester",
        TesterRole::Technical => "Technical Tester",
        TesterRole::Performance => "Performance Tester",
        TesterRole::Reviewer => "Launch Reviewer",
    }
}

#[cfg(test)]
mod tests;
