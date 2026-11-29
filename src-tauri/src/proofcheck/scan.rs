//! The project-scan model: findings, the deterministic launch and security
//! scores, the release verdict, coverage, deduplication and the per-workspace
//! triage decisions. This module owns the *shapes* and the *pure arithmetic*.
//! Anything that spawns a process, launches an agent or touches the workspace
//! file lives in the orchestrator and in `lib.rs`, the same split every other
//! FlagForge AI feature keeps.
//!
//! Two rules run through everything here. Severity is not confidence: a
//! Critical finding the checks could not confirm never moves a score like a
//! Confirmed one does. And nothing is invented: a finding exists only because
//! a stage recorded evidence for it, and the scores are a documented function
//! of those findings and of which stages actually completed.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use super::discovery::ProjectProfile;

pub const MAX_FINDINGS: usize = 500;
pub const MAX_EVIDENCE_PER_FINDING: usize = 6;
pub const MAX_EVIDENCE_CHARS: usize = 1_600;
pub const SCAN_HISTORY: usize = 40;

/// How deep a scan goes. Named to match the UI cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanMode {
    Quick,
    Standard,
    Full,
}

impl ScanMode {
    /// Full weighting puts security at 25%. Quick/Standard reduce security's
    /// pull because they do not run the full security pipeline, so a clean
    /// security slice there means "not deeply tested", not "safe".
    pub fn security_weight(self) -> u32 {
        match self {
            ScanMode::Quick => 10,
            ScanMode::Standard => 18,
            ScanMode::Full => 25,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanStatus {
    Queued,
    Discovering,
    Running,
    /// The autonomous adversarial investigation is executing.
    Investigating,
    Verifying,
    Reviewing,
    Complete,
    Failed,
    Cancelled,
}

impl ScanStatus {
    pub fn is_live(self) -> bool {
        matches!(
            self,
            ScanStatus::Queued
                | ScanStatus::Discovering
                | ScanStatus::Running
                | ScanStatus::Investigating
                | ScanStatus::Verifying
                | ScanStatus::Reviewing
        )
    }
}

/// The user-facing outcome of a finished scan. This is deliberately separate
/// from [`ScanStatus`]: a scan can finish its workflow while still having
/// unavailable scanners, skipped stages, or an unconfigured runtime target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScanCompletionStatus {
    Complete,
    CompleteWithLimitations,
    Partial,
    Failed,
}

impl Default for ScanCompletionStatus {
    fn default() -> Self {
        // Older persisted records have no coverage proof. Treating them as
        // limited is safer than silently upgrading them to a complete claim.
        Self::CompleteWithLimitations
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    /// Highest first so `Ord` sorts severest-first with a plain sort.
    Critical,
    High,
    Medium,
    Low,
    Info,
    /// The source confirmed the finding exists but did not supply a severity
    /// ProofCheck can parse authoritatively. Unknown never scores as a guessed
    /// Medium/High/Low value.
    Unknown,
}

impl Severity {
    pub fn from_label(text: &str) -> Option<Severity> {
        match text.trim().to_ascii_uppercase().as_str() {
            "CRITICAL" => Some(Severity::Critical),
            "HIGH" => Some(Severity::High),
            "MEDIUM" | "MODERATE" => Some(Severity::Medium),
            "LOW" => Some(Severity::Low),
            "INFO" | "INFORMATIONAL" | "NONE" => Some(Severity::Info),
            "UNKNOWN" | "UNRATED" => Some(Severity::Unknown),
            _ => None,
        }
    }
}

/// The verification pipeline states. A scanner hit or an agent claim starts at
/// `Detected` and only a verification pass moves it to `Confirmed`/`Likely` or
/// retires it. `FalsePositive` is set by verification; the user's own triage is
/// held separately in [`Triage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingStatus {
    Detected,
    Verifying,
    Confirmed,
    /// Independent deterministic evidence is strong, but not a reproducible
    /// runtime or test proof. This is distinct from severity.
    HighConfidence,
    Likely,
    /// Evidence exists, but an important boundary is still uncertain.
    NeedsReview,
    /// A recorded observation that is not a security penalty.
    Informational,
    Unconfirmed,
    FalsePositive,
}

impl FindingStatus {
    /// Deterministic risk weight for scoring. A finding can affect the score
    /// before it is fully confirmed, but uncertain evidence never receives
    /// full impact. AI output alone never increases this value.
    pub fn score_factor(self) -> f64 {
        match self {
            FindingStatus::Confirmed => 1.0,
            FindingStatus::HighConfidence => 0.9,
            FindingStatus::Likely => 0.6,
            FindingStatus::NeedsReview => 0.35,
            FindingStatus::Detected | FindingStatus::Verifying => 0.0,
            FindingStatus::Informational
            | FindingStatus::Unconfirmed
            | FindingStatus::FalsePositive => 0.0,
        }
    }

    /// Whether a finding contributes a confidence-adjusted risk penalty.
    pub fn is_scored(self) -> bool {
        self.score_factor() > 0.0
    }

    pub fn is_review_only(self) -> bool {
        matches!(
            self,
            FindingStatus::Detected
                | FindingStatus::Verifying
                | FindingStatus::Likely
                | FindingStatus::NeedsReview
                | FindingStatus::Unconfirmed
        )
    }
}

/// The user's persisted decision about a finding, independent of the scan's own
/// verification. Kept per workspace so re-runs remember it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Triage {
    #[default]
    Open,
    FalsePositive,
    AcceptedRisk,
    Fixed,
}

impl Triage {
    /// A finding the user set aside no longer counts against the score.
    pub fn suppresses(self) -> bool {
        matches!(
            self,
            Triage::FalsePositive | Triage::AcceptedRisk | Triage::Fixed
        )
    }
}

/// The bucket a finding belongs to — both the bug families and the security
/// families the Security tab groups by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Category {
    Build,
    Tests,
    Runtime,
    Frontend,
    Backend,
    Api,
    Database,
    Configuration,
    Dependency,
    Deployment,
    // Security families.
    Secret,
    Authentication,
    Authorization,
    StaticSecurity,
    Infrastructure,
    SupplyChain,
    AiSecurity,
}

impl Category {
    /// Whether a finding in this category belongs on the Security tab.
    pub fn is_security(self) -> bool {
        matches!(
            self,
            Category::Secret
                | Category::Authentication
                | Category::Authorization
                | Category::StaticSecurity
                | Category::Infrastructure
                | Category::SupplyChain
                | Category::AiSecurity
                | Category::Dependency
        )
    }
}

/// Where the score comes from. Fixed weights, adapted per mode for security.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScoreCategory {
    BuildHealth,
    AutomatedTests,
    RuntimeStability,
    CoreFunctionality,
    Security,
    Configuration,
    Maintainability,
}

impl ScoreCategory {
    pub const ALL: [ScoreCategory; 7] = [
        ScoreCategory::BuildHealth,
        ScoreCategory::AutomatedTests,
        ScoreCategory::RuntimeStability,
        ScoreCategory::CoreFunctionality,
        ScoreCategory::Security,
        ScoreCategory::Configuration,
        ScoreCategory::Maintainability,
    ];
    /// Base weight before the per-mode security adjustment.
    pub fn base_weight(self) -> u32 {
        match self {
            ScoreCategory::BuildHealth => 15,
            ScoreCategory::AutomatedTests => 15,
            ScoreCategory::RuntimeStability => 15,
            ScoreCategory::CoreFunctionality => 15,
            ScoreCategory::Security => 25,
            ScoreCategory::Configuration => 10,
            ScoreCategory::Maintainability => 5,
        }
    }
    /// Which finding categories subtract from this score category.
    fn scores_finding(self, category: Category) -> bool {
        match self {
            ScoreCategory::BuildHealth => matches!(category, Category::Build),
            ScoreCategory::AutomatedTests => matches!(category, Category::Tests),
            ScoreCategory::RuntimeStability => matches!(category, Category::Runtime),
            ScoreCategory::CoreFunctionality => {
                matches!(
                    category,
                    Category::Frontend | Category::Backend | Category::Api | Category::Database
                )
            }
            ScoreCategory::Security => category.is_security(),
            ScoreCategory::Configuration => {
                matches!(category, Category::Configuration | Category::Deployment)
            }
            // Maintainability is a residual: it has no findings of its own and
            // reflects error-handling/robustness signals the agents record as
            // low-severity StaticSecurity/Runtime notes. Kept simple: it starts
            // full and is only touched by explicitly-tagged maintainability
            // findings, which today arrive as Info-level Runtime notes.
            ScoreCategory::Maintainability => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Evidence {
    /// `build` | `test` | `runtime` | `console` | `http` | `scanner` |
    /// `source` | `config` | `dataflow` — a fixed vocabulary.
    pub kind: String,
    /// Where it came from: a file path, a command, a scanner name.
    pub source: String,
    pub detail: String,
    pub at: u64,
}

/// Evidence vocabulary used by deterministic verification. The wire model
/// remains a string for backwards compatibility with persisted scans, while
/// this enum prevents producers from having to agree on prose labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceKind {
    StaticCode,
    Ast,
    DataFlow,
    Taint,
    ControlFlow,
    Dependency,
    Configuration,
    Tauri,
    Runtime,
    Test,
    AiReasoning,
    Scanner,
}

impl EvidenceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EvidenceKind::StaticCode => "staticCode",
            EvidenceKind::Ast => "ast",
            EvidenceKind::DataFlow => "dataflow",
            EvidenceKind::Taint => "taint",
            EvidenceKind::ControlFlow => "controlflow",
            EvidenceKind::Dependency => "dependency",
            EvidenceKind::Configuration => "config",
            EvidenceKind::Tauri => "tauri",
            EvidenceKind::Runtime => "runtime",
            EvidenceKind::Test => "test",
            EvidenceKind::AiReasoning => "aiReasoning",
            EvidenceKind::Scanner => "scanner",
        }
    }
}

impl Evidence {
    pub fn is_kind(&self, kind: EvidenceKind) -> bool {
        self.kind.eq_ignore_ascii_case(kind.as_str())
            || matches!(
                (kind, self.kind.to_ascii_lowercase().as_str()),
                (EvidenceKind::StaticCode, "source" | "static")
                    | (EvidenceKind::DataFlow, "data-flow" | "data_flow")
                    | (EvidenceKind::ControlFlow, "control-flow" | "control_flow")
                    | (EvidenceKind::AiReasoning, "ai" | "agent")
            )
    }
}

/// The exact outcome of a build/test/typecheck command. These states are kept
/// separate so a missing executable, a timeout, a disabled command policy, and
/// a real non-zero exit can never collapse into a generic pass/fail claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandCheckStatus {
    Passed,
    Failed,
    NotRun,
    NotApplicable,
    Blocked,
    ToolUnavailable,
    CommandFailed,
    InvalidOutput,
    TimedOut,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandCheck {
    pub label: String,
    pub kind: String,
    pub program: String,
    pub args: Vec<String>,
    pub status: CommandCheckStatus,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub signal: Option<i32>,
    pub duration_ms: u64,
    #[serde(default)]
    pub stdout_tail: String,
    #[serde(default)]
    pub stderr_tail: String,
}

/// A verification pass's outcome, recorded so the report can show that a second
/// agent looked at a Critical/High finding and what it decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub decided: FindingStatus,
    pub rationale: String,
    pub by: String,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// Assigned severest-first at review time: `BUG-001`, `SEC-001`, …
    pub id: String,
    /// The stable check identity, used to deduplicate within a scan and to
    /// match the same issue across scans. Never prose.
    pub code: String,
    pub category: Category,
    pub title: String,
    pub description: String,
    pub severity: Severity,
    /// Whether `severity` is an external score or ProofCheck's own estimate.
    pub severity_source: SeveritySource,
    /// 0–100. Distinct from severity.
    pub confidence: u8,
    pub status: FindingStatus,
    #[serde(default)]
    pub triage: Triage,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
    #[serde(default)]
    pub cwe_id: Option<String>,
    #[serde(default)]
    pub owasp_category: Option<String>,
    #[serde(default)]
    pub cve_ids: Vec<String>,
    #[serde(default)]
    pub known_exploited: bool,
    #[serde(default)]
    pub scanner_source: Option<String>,
    #[serde(default)]
    pub affected_component: Option<String>,
    #[serde(default)]
    pub fixed_version: Option<String>,
    /// `direct`, `transitive`, or `unknown`; a scanner must prove this before
    /// the report claims reachability through the dependency graph.
    #[serde(default)]
    pub dependency_scope: Option<String>,
    #[serde(default)]
    pub advisory_source: Option<String>,
    pub recommendation: String,
    /// The stage/agent that produced it.
    pub detected_by: String,
    #[serde(default)]
    pub verification: Option<Verification>,
    pub evidence: Vec<Evidence>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SeveritySource {
    /// From a vulnerability database / scanner (CVSS, OSV, etc.).
    External,
    /// ProofCheck's own impact estimate — labelled as such in the UI.
    Estimated,
}

impl Finding {
    /// True for findings that both a verification decision and the user's
    /// triage leave counting against the scores.
    pub fn counts(&self) -> bool {
        self.status.is_scored() && !self.triage.suppresses()
    }

    /// A short human label for the category, for observations and events.
    #[allow(dead_code)]
    pub fn category_label(&self) -> &'static str {
        match self.category {
            Category::Build => "build",
            Category::Tests => "tests",
            Category::Runtime => "runtime",
            Category::Frontend => "frontend",
            Category::Backend => "backend",
            Category::Api => "api",
            Category::Database => "database",
            Category::Configuration => "configuration",
            Category::Dependency => "dependency",
            Category::Deployment => "deployment",
            Category::Secret => "secret",
            Category::Authentication => "authentication",
            Category::Authorization => "authorization",
            Category::StaticSecurity => "static-security",
            Category::Infrastructure => "infrastructure",
            Category::SupplyChain => "supply-chain",
            Category::AiSecurity => "ai-security",
        }
    }
}

/* --- stages & agents (progress + coverage inputs) --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageState {
    Waiting,
    Running,
    Complete,
    /// The stage ran but could not finish its work. Its ground is untested.
    Failed,
    /// The mode or profile left this stage out.
    Skipped,
}

/// One stage in the swarm progress view. `agent` names the specialized role
/// (Coordinator, Build & Test, Dependency Security, Verification, …).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stage {
    pub id: String,
    pub label: String,
    pub state: StageState,
    /// One concise operational line — never model prose.
    pub activity: String,
    pub findings: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineEvent {
    pub at: u64,
    pub kind: String,
    pub message: String,
}

/* --- coverage --- */

/// Coverage is discovered-vs-inspected, never a guess. Each row is a count
/// pair; the percentage is derived and `None` when nothing of that kind exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageRow {
    pub label: String,
    pub discovered: u32,
    pub inspected: u32,
}

// The coverage percentage (inspected / discovered) is rendered by the frontend
// (`coveragePct` in `proofcheck2.ts`); the row carries the raw counts so the
// number is never fabricated.

/* --- scoring --- */

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryScore {
    pub category: ScoreCategory,
    /// `None` when the category was not evaluated (its stage never ran). A
    /// skipped stage is never scored as 100.
    pub score: Option<u32>,
    pub weight_pct: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreBreakdown {
    pub categories: Vec<CategoryScore>,
    /// Weighted mean over the evaluated categories, weights renormalised.
    pub launch_score: u32,
    /// A separate 0–100 security-only score.
    /// `None` when no security stage ran. A skipped security audit is not a
    /// zero-score audit.
    pub security_score: Option<u32>,
    /// Weighted inspected/discovered coverage used by the score. `None` means
    /// no coverage denominator was available, which is itself a limitation.
    #[serde(default)]
    pub coverage_pct: Option<u8>,
    /// Points removed from the raw weighted score because analysis coverage
    /// was incomplete. This makes a clean partial scan distinguishable from a
    /// clean broad scan without giving every skipped check a fake finding.
    #[serde(default)]
    pub coverage_penalty: u32,
    pub verdict: Verdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Verdict {
    Inconclusive,
    ReadyToLaunch,
    ReadyWithWarnings,
    NotReady,
    BlockedByCritical,
}

/// The penalty one counted finding deals to its score category, in points off
/// 100. Breadth (many files/components) is not modelled here beyond severity —
/// dependency and code findings already dedupe per component.
fn severity_penalty(severity: Severity) -> f64 {
    match severity {
        Severity::Critical => 40.0,
        Severity::High => 18.0,
        Severity::Medium => 7.0,
        Severity::Low => 2.5,
        Severity::Info => 0.0,
        Severity::Unknown => 0.0,
    }
}

/// Confidence scales the penalty: a 60%-confidence High hurts less than a
/// 100%-confidence one. Confidence below 40 is treated as too weak to score.
fn confidence_factor(confidence: u8) -> f64 {
    if confidence < 40 {
        0.0
    } else {
        f64::from(confidence) / 100.0
    }
}

/// Which stages completed, so the scorer knows which categories were actually
/// evaluated. Built from the stage list by the orchestrator.
#[derive(Debug, Clone, Default)]
pub struct EvaluatedStages {
    pub build: bool,
    pub tests: bool,
    pub runtime: bool,
    pub functionality: bool,
    pub security: bool,
    pub configuration: bool,
    pub maintainability: bool,
}

impl EvaluatedStages {
    fn evaluated(&self, category: ScoreCategory) -> bool {
        match category {
            ScoreCategory::BuildHealth => self.build,
            ScoreCategory::AutomatedTests => self.tests,
            ScoreCategory::RuntimeStability => self.runtime,
            ScoreCategory::CoreFunctionality => self.functionality,
            ScoreCategory::Security => self.security,
            ScoreCategory::Configuration => self.configuration,
            ScoreCategory::Maintainability => self.maintainability,
        }
    }
}

/// The deterministic scorer. Every score category starts at 100; each finding
/// that counts subtracts `severity_penalty × confidence_factor` from its
/// category; categories floor at 0. A category whose stage never ran scores
/// `None` and is excluded from the weighted mean (its weight renormalised).
/// Security's weight follows the mode. The security score is the Security
/// category evaluated on its own 0–100 scale.
pub fn score(findings: &[Finding], stages: &EvaluatedStages, mode: ScanMode) -> ScoreBreakdown {
    score_with_coverage(findings, stages, mode, None)
}

/// Scores risk and analysis completeness separately, then combines them. A
/// scan with no findings but only 40% inspected coverage cannot receive the
/// same result as a broad clean scan. The formula is intentionally simple and
/// visible: `raw × (0.65 + 0.35 × coverage/100)`.
pub fn score_with_coverage(
    findings: &[Finding],
    stages: &EvaluatedStages,
    mode: ScanMode,
    coverage_pct: Option<u8>,
) -> ScoreBreakdown {
    let counted: Vec<&Finding> = findings.iter().filter(|f| f.counts()).collect();

    let category_score = |score_cat: ScoreCategory| -> Option<u32> {
        if !stages.evaluated(score_cat) {
            return None;
        }
        let spent: f64 = counted
            .iter()
            .filter(|f| score_cat.scores_finding(f.category))
            .map(|f| {
                severity_penalty(f.severity)
                    * confidence_factor(f.confidence)
                    * f.status.score_factor()
            })
            .sum();
        Some((100.0 - spent).max(0.0).round() as u32)
    };

    let categories: Vec<CategoryScore> = ScoreCategory::ALL
        .iter()
        .map(|category| {
            let weight = if *category == ScoreCategory::Security {
                mode.security_weight()
            } else {
                category.base_weight()
            };
            CategoryScore {
                category: *category,
                score: category_score(*category),
                weight_pct: weight,
            }
        })
        .collect();

    let weight_total: f64 = categories
        .iter()
        .filter(|c| c.score.is_some())
        .map(|c| f64::from(c.weight_pct))
        .sum();
    let security_score =
        category_score(ScoreCategory::Security).map(|score| apply_coverage(score, coverage_pct).0);

    let raw_launch_score = if weight_total > 0.0 {
        (categories
            .iter()
            .filter_map(|c| c.score.map(|s| f64::from(s) * f64::from(c.weight_pct)))
            .sum::<f64>()
            / weight_total)
            .round() as u32
    } else {
        0
    };
    let (launch_score, coverage_penalty) = apply_coverage(raw_launch_score, coverage_pct);

    let verdict = verdict(&counted, stages, launch_score);

    ScoreBreakdown {
        categories,
        launch_score,
        security_score,
        coverage_pct,
        coverage_penalty,
        verdict,
    }
}

fn apply_coverage(score: u32, coverage_pct: Option<u8>) -> (u32, u32) {
    let Some(coverage) = coverage_pct else {
        return (score, 0);
    };
    let factor = 0.65 + (f64::from(coverage.min(100)) / 100.0) * 0.35;
    let adjusted = (f64::from(score) * factor).round() as u32;
    (adjusted, score.saturating_sub(adjusted))
}

/// Derives verification from the evidence actually attached to a finding.
/// This is deliberately conservative: AI reasoning can support a decision but
/// cannot satisfy any of these deterministic evidence combinations by itself.
pub fn status_from_evidence(finding: &Finding) -> FindingStatus {
    if finding.status == FindingStatus::FalsePositive {
        return FindingStatus::FalsePositive;
    }
    if finding.severity == Severity::Info {
        return FindingStatus::Informational;
    }
    let has = |kind| finding.evidence.iter().any(|e| e.is_kind(kind));
    let has_runtime = has(EvidenceKind::Runtime);
    let has_test = has(EvidenceKind::Test);
    let has_dependency = has(EvidenceKind::Dependency) || has(EvidenceKind::Scanner);
    let has_flow = has(EvidenceKind::DataFlow) || has(EvidenceKind::Taint);
    let has_code = has(EvidenceKind::StaticCode) || has(EvidenceKind::Ast);
    let has_control = has(EvidenceKind::ControlFlow);

    if has_runtime
        && (has_test
            || finding.evidence.iter().any(|e| {
                let detail = e.detail.to_ascii_lowercase();
                detail.contains("status=")
                    && detail.contains("expected=")
                    && detail.contains("observed=")
            }))
    {
        return FindingStatus::Confirmed;
    }
    if has_test {
        return FindingStatus::HighConfidence;
    }
    if has_dependency && finding.scanner_source.is_some() && finding.confidence >= 80 {
        return FindingStatus::HighConfidence;
    }
    if has_code && has_flow && has_control {
        return FindingStatus::HighConfidence;
    }
    if has_code && has_flow {
        return FindingStatus::Likely;
    }
    if has_code || has_flow || has(EvidenceKind::Configuration) || has(EvidenceKind::Tauri) {
        return FindingStatus::NeedsReview;
    }
    FindingStatus::Unconfirmed
}

/// The verdict rules:
/// - `BlockedByCritical` — any *confirmed* Critical finding, including a
///   failed build / failed startup recorded as a Critical issue.
/// - `NotReady` — three or more confirmed High findings, or a launch score
///   under 55. High-confidence/likely findings contribute through their
///   confidence-adjusted weights but do not claim a confirmed block.
/// - `ReadyWithWarnings` — at least one counted High/Medium, score ≥ 55.
/// - `ReadyToLaunch` — no confirmed High or Critical findings and score ≥ 80.
fn verdict(counted: &[&Finding], stages: &EvaluatedStages, launch_score: u32) -> Verdict {
    let criticals = counted
        .iter()
        .filter(|f| f.severity == Severity::Critical && f.status == FindingStatus::Confirmed)
        .count();
    let highs = counted
        .iter()
        .filter(|f| f.severity == Severity::High && f.status == FindingStatus::Confirmed)
        .count();
    if criticals > 0 {
        return Verdict::BlockedByCritical;
    }
    if highs >= 3 || (!counted.is_empty() && launch_score < 55) {
        return Verdict::NotReady;
    }
    if counted.iter().any(|f| f.severity == Severity::Unknown) {
        return Verdict::Inconclusive;
    }
    if !stages.build || !stages.tests || !stages.runtime || !stages.security {
        return Verdict::Inconclusive;
    }
    if highs > 0
        || counted.iter().any(|f| {
            matches!(f.severity, Severity::Critical | Severity::Medium)
                || f.status != FindingStatus::Confirmed
        })
        || launch_score < 80
    {
        return Verdict::ReadyWithWarnings;
    }
    Verdict::ReadyToLaunch
}

/* --- deduplication & numbering --- */

/// Merges only findings whose identity is strong enough to prove they describe
/// the same underlying issue. Similar prose is deliberately *not* an identity
/// signal: two bugs may have the same title, CWE, or detector code while living
/// on different lines/components/advisories.
///
/// Final ids are content-derived rather than sequence-derived. That makes the
/// same issue keep the same id across repeated scans even when discovery order
/// or timestamps differ.
pub fn finalize(findings: Vec<Finding>) -> Vec<Finding> {
    let mut merged: Vec<Finding> = Vec::new();
    for finding in findings {
        match merged
            .iter_mut()
            .find(|existing| same_finding_identity(existing, &finding))
        {
            Some(existing) => {
                merge_equivalent(existing, finding);
            }
            None => {
                if merged.len() < MAX_FINDINGS {
                    merged.push(finding);
                }
            }
        }
    }

    merged.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then(b.confidence.cmp(&a.confidence))
            .then(finding_identity_seed(a).cmp(&finding_identity_seed(b)))
    });
    for finding in merged.iter_mut() {
        finding.cve_ids.sort();
        finding.cve_ids.dedup();
        finding
            .evidence
            .sort_by(|a, b| evidence_key(a).cmp(&evidence_key(b)));
        finding
            .evidence
            .dedup_by(|a, b| evidence_key(a) == evidence_key(b));
        finding.evidence.truncate(MAX_EVIDENCE_PER_FINDING);
        finding.id = stable_finding_id(finding);
    }
    merged
}

fn same_finding_identity(existing: &Finding, incoming: &Finding) -> bool {
    if static_runtime_correlated(existing, incoming) {
        return true;
    }
    if normalize_path(existing.file.as_deref()) != normalize_path(incoming.file.as_deref()) {
        return false;
    }

    let existing_code = normalize_finding_text(&existing.code);
    let incoming_code = normalize_finding_text(&incoming.code);
    let same_code = !existing_code.is_empty() && existing_code == incoming_code;

    let existing_cves: BTreeSet<String> = existing
        .cve_ids
        .iter()
        .map(|value| value.trim().to_ascii_uppercase())
        .filter(|value| !value.is_empty())
        .collect();
    let incoming_cves: BTreeSet<String> = incoming
        .cve_ids
        .iter()
        .map(|value| value.trim().to_ascii_uppercase())
        .filter(|value| !value.is_empty())
        .collect();
    if !existing_cves.is_empty() || !incoming_cves.is_empty() {
        if existing_cves.is_disjoint(&incoming_cves) {
            return false;
        }
        return same_component(existing, incoming);
    }

    if existing.affected_component.is_some() || incoming.affected_component.is_some() {
        return same_code && same_component(existing, incoming);
    }

    if existing.start_line.is_some()
        || incoming.start_line.is_some()
        || existing.end_line.is_some()
        || incoming.end_line.is_some()
    {
        if existing.start_line != incoming.start_line || existing.end_line != incoming.end_line {
            return false;
        }
        if same_code {
            return true;
        }
    }

    // With no concrete location/component/advisory, require matching detector
    // identity *and* at least one identical evidence anchor. This intentionally
    // prefers an occasional duplicate over collapsing two distinct defects.
    same_code && evidence_overlap(existing, incoming)
}

/// Correlates independent static and runtime evidence even when the runtime
/// report has no repository file anchor. Endpoint/CWE agreement is required;
/// a generic HTTP observation cannot merge unrelated findings.
fn static_runtime_correlated(existing: &Finding, incoming: &Finding) -> bool {
    let existing_runtime = existing
        .evidence
        .iter()
        .any(|e| e.is_kind(EvidenceKind::Runtime));
    let incoming_runtime = incoming
        .evidence
        .iter()
        .any(|e| e.is_kind(EvidenceKind::Runtime));
    if existing_runtime == incoming_runtime || existing.category != incoming.category {
        return false;
    }
    let same_cwe = existing.cwe_id.as_deref().is_some_and(|cwe| {
        incoming
            .cwe_id
            .as_deref()
            .is_some_and(|other| cwe.eq_ignore_ascii_case(other))
    });
    if !same_cwe {
        return false;
    }
    let static_finding = if existing_runtime { incoming } else { existing };
    let runtime_finding = if existing_runtime { existing } else { incoming };
    let static_routes = route_signatures(static_finding);
    let runtime_routes = route_signatures(runtime_finding);
    !static_routes.is_empty()
        && static_routes
            .iter()
            .any(|route| runtime_routes.contains(route))
}

fn route_signatures(finding: &Finding) -> BTreeSet<String> {
    let mut routes = BTreeSet::new();
    let mut values = Vec::new();
    if let Some(component) = finding.affected_component.as_deref() {
        values.push(component);
    }
    for evidence in &finding.evidence {
        values.push(evidence.source.as_str());
        values.push(evidence.detail.as_str());
    }
    for value in values {
        for token in value.split(|character: char| {
            character.is_whitespace()
                || matches!(character, '\'' | '"' | '`' | '(' | ')' | ',' | ';')
        }) {
            let Some(route) = token.strip_prefix('/') else {
                continue;
            };
            if route.is_empty() || route.starts_with('/') {
                continue;
            }
            let route =
                route.trim_matches(|character: char| matches!(character, '.' | ':' | '}' | ']'));
            let signature = route
                .split('/')
                .map(|segment| {
                    if segment.starts_with(':')
                        || (segment.starts_with('{') && segment.ends_with('}'))
                        || segment.chars().all(|character| character.is_ascii_digit())
                    {
                        ":param"
                    } else {
                        segment
                    }
                })
                .collect::<Vec<_>>()
                .join("/");
            if !signature.is_empty() {
                routes.insert(format!("/{signature}"));
            }
        }
    }
    routes
}

fn same_component(a: &Finding, b: &Finding) -> bool {
    match (
        a.affected_component.as_deref(),
        b.affected_component.as_deref(),
    ) {
        (Some(left), Some(right)) => normalize_finding_text(left) == normalize_finding_text(right),
        (None, None) => true,
        _ => false,
    }
}

fn evidence_overlap(a: &Finding, b: &Finding) -> bool {
    let left: BTreeSet<String> = a.evidence.iter().map(evidence_key).collect();
    b.evidence
        .iter()
        .map(evidence_key)
        .any(|key| left.contains(&key))
}

fn evidence_key(evidence: &Evidence) -> String {
    format!(
        "{}|{}|{}",
        normalize_finding_text(&evidence.kind),
        normalize_path(Some(&evidence.source)),
        normalize_finding_text(&evidence.detail)
    )
}

fn normalize_path(path: Option<&str>) -> String {
    let mut value = path.unwrap_or_default().trim().replace('\\', "/");
    while value.starts_with("./") {
        value.drain(..2);
    }
    while value.contains("//") {
        value = value.replace("//", "/");
    }
    value
}

fn merge_equivalent(existing: &mut Finding, incoming: Finding) {
    // Canonicalize detector identity so merge order cannot change the id.
    if normalize_finding_text(&incoming.code) < normalize_finding_text(&existing.code) {
        existing.code = incoming.code.clone();
    }

    // Independent runtime evidence is stronger than either detector alone.
    // Generic observations get a small corroboration bump; an expected-vs-
    // observed assertion gets a larger one. Everything else remains
    // conservative and uses the weaker producer's confidence.
    let independent_runtime = static_runtime_correlated(existing, &incoming);
    if independent_runtime {
        let asserted = existing
            .evidence
            .iter()
            .chain(incoming.evidence.iter())
            .any(|evidence| {
                evidence.is_kind(EvidenceKind::Runtime)
                    && evidence.detail.contains("expected=")
                    && evidence.detail.contains("observed=")
            });
        let bump = if asserted { 10 } else { 3 };
        existing.confidence = existing
            .confidence
            .max(incoming.confidence)
            .saturating_add(bump)
            .min(100);
    } else {
        existing.confidence = existing.confidence.min(incoming.confidence);
    }

    // Prefer an externally-scored severity over an estimate. When two equally
    // authoritative sources disagree, retain the less severe value and record
    // the conflict rather than silently escalating the issue.
    if existing.severity != incoming.severity {
        let previous = existing.severity;
        match (existing.severity_source, incoming.severity_source) {
            (SeveritySource::Estimated, SeveritySource::External) => {
                existing.severity = incoming.severity;
                existing.severity_source = SeveritySource::External;
            }
            (SeveritySource::External, SeveritySource::Estimated) => {}
            _ => existing.severity = existing.severity.max(incoming.severity),
        }
        existing.evidence.push(Evidence {
            kind: "merge-conflict".into(),
            source: "ProofCheck deduplication".into(),
            detail: format!(
                "Equivalent detectors disagreed on severity ({previous:?} vs {:?}); ProofCheck did not escalate solely because of the merge.",
                incoming.severity
            ),
            at: existing.created_at.min(incoming.created_at),
        });
    }

    existing.status = merge_status(existing.status, incoming.status);
    existing.known_exploited = existing.known_exploited || incoming.known_exploited;
    existing.created_at = existing.created_at.min(incoming.created_at);

    if existing.detected_by != incoming.detected_by {
        let mut sources = existing
            .detected_by
            .split(" + ")
            .chain(incoming.detected_by.split(" + "))
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        sources.sort();
        sources.dedup();
        existing.detected_by = sources.join(" + ");
    }

    for cve in incoming.cve_ids {
        if !existing
            .cve_ids
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&cve))
        {
            existing.cve_ids.push(cve);
        }
    }
    existing.evidence.extend(incoming.evidence);
}

fn merge_status(a: FindingStatus, b: FindingStatus) -> FindingStatus {
    use FindingStatus::*;
    if a == b {
        return a;
    }
    if matches!(a, Confirmed) || matches!(b, Confirmed) {
        return Confirmed;
    }
    if matches!(a, HighConfidence) || matches!(b, HighConfidence) {
        return HighConfidence;
    }
    if matches!(a, FalsePositive) || matches!(b, FalsePositive) {
        return Unconfirmed;
    }
    if matches!(a, NeedsReview) || matches!(b, NeedsReview) {
        return NeedsReview;
    }
    if matches!(a, Unconfirmed) || matches!(b, Unconfirmed) {
        return Unconfirmed;
    }
    if matches!(a, Likely) || matches!(b, Likely) {
        return Likely;
    }
    Detected
}

fn finding_identity_seed(finding: &Finding) -> String {
    let mut cves = finding
        .cve_ids
        .iter()
        .map(|value| value.trim().to_ascii_uppercase())
        .collect::<Vec<_>>();
    cves.sort();
    cves.dedup();
    let has_concrete_anchor = finding.start_line.is_some()
        || finding.end_line.is_some()
        || finding.affected_component.is_some()
        || !cves.is_empty();
    let evidence_anchor = if has_concrete_anchor {
        String::new()
    } else {
        finding
            .evidence
            .iter()
            .map(evidence_key)
            .min()
            .unwrap_or_default()
    };
    format!(
        "{:?}|{}|{}|{:?}|{:?}|{}|{}|{}|{}",
        finding.category,
        normalize_finding_text(&finding.code),
        normalize_path(finding.file.as_deref()),
        finding.start_line,
        finding.end_line,
        finding
            .affected_component
            .as_deref()
            .map(normalize_finding_text)
            .unwrap_or_default(),
        finding
            .cwe_id
            .as_deref()
            .map(|value| value.to_ascii_uppercase())
            .unwrap_or_default(),
        cves.join(","),
        evidence_anchor,
    )
}

fn stable_finding_id(finding: &Finding) -> String {
    // FNV-1a is simple, deterministic, and independent of Rust's randomized
    // hash-map state. The full 64 bits are kept to make accidental collisions
    // vanishingly unlikely in a scan-sized data set.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in finding_identity_seed(finding).as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let prefix = if finding.category.is_security() {
        "SEC"
    } else {
        "BUG"
    };
    format!("{prefix}-{hash:016x}")
}

fn normalize_finding_text(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect()
}

/* --- the scan record --- */

/// Which agent CLI this scan's agent stages ran under. Recorded so the report
/// says whose account did the analysis — and whether FlagForge AI had to fall
/// back from Claude Code to another CLI authorized on this machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanAgentRuntime {
    pub id: String,
    pub display_name: String,
    /// True when this was not the preferred default (Claude Code).
    pub fallback: bool,
    /// True when the CLI's own status command confirmed a sign-in; false when
    /// the sign-in was unproven but launchable.
    pub signed_in_confirmed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRecord {
    pub id: String,
    pub workspace_id: String,
    /// Per-workspace sequence — "Scan #7".
    pub number: u32,
    pub mode: ScanMode,
    pub status: ScanStatus,
    #[serde(default)]
    pub completion_status: ScanCompletionStatus,
    pub profile: ProjectProfile,
    pub started_at: u64,
    #[serde(default)]
    pub finished_at: Option<u64>,
    /// The agent CLI the agent stages ran under, or `None` when no authorized
    /// CLI could run them (those stages are then recorded as untested, never
    /// passed).
    #[serde(default)]
    pub agent_runtime: Option<ScanAgentRuntime>,
    /// A runtime target is present only when the user explicitly authorized
    /// local HTTP testing for this scan. Candidates are discovery hints, not
    /// permission to start or probe a process.
    #[serde(default)]
    pub runtime_target: Option<super::tools::AuthorizedTarget>,
    #[serde(default)]
    pub runtime_candidates: Vec<super::tools::RuntimeTargetCandidate>,
    pub stages: Vec<Stage>,
    pub timeline: Vec<TimelineEvent>,
    pub findings: Vec<Finding>,
    /// Auditable build/test/typecheck execution records. A command that did not
    /// run still gets a row with an explicit non-passing state.
    #[serde(default)]
    pub command_checks: Vec<CommandCheck>,
    #[serde(default)]
    pub coverage: Vec<CoverageRow>,
    #[serde(default)]
    pub breakdown: Option<ScoreBreakdown>,
    #[serde(default)]
    pub summary: Option<String>,
    /// The final AI-written review, backed only by structured findings.
    #[serde(default)]
    pub final_review: Option<String>,
    /// Names of stages the mode/profile did not run.
    #[serde(default)]
    pub checks_skipped: Vec<String>,
    /// Security tools that were not available on this machine.
    #[serde(default)]
    pub tools_unavailable: Vec<String>,
    #[serde(default)]
    pub files_analyzed: u32,
    #[serde(default)]
    pub dependencies_checked: u32,
    #[serde(default)]
    pub routes_tested: u32,
    #[serde(default)]
    pub analysis_symbols: u32,
    #[serde(default)]
    pub analysis_edges: u32,
    /// Git status before and after, so the report can prove read-only.
    #[serde(default)]
    pub repo_dirty_before: bool,
    #[serde(default)]
    pub repo_modified: bool,
    #[serde(default)]
    pub failure_reason: Option<String>,
    /// The autonomous investigation record, present when the scan ran the
    /// adversarial investigation stage (Standard/Full).
    #[serde(default)]
    pub investigation: Option<super::investigation::InvestigationState>,
}

impl ScanRecord {
    pub fn push_event(&mut self, at: u64, kind: &str, message: &str) {
        if self.timeline.len() >= 200 {
            return;
        }
        self.timeline.push(TimelineEvent {
            at,
            kind: kind.to_string(),
            message: crate::credentials::redact(message),
        });
    }

    pub fn stage_mut(&mut self, id: &str) -> Option<&mut Stage> {
        self.stages.iter_mut().find(|stage| stage.id == id)
    }

    /// Severest-first counts of scoring findings, for the summary tiles.
    pub fn severity_counts(&self) -> [usize; 6] {
        let mut counts = [0usize; 6];
        for finding in &self.findings {
            if !finding.counts() {
                continue;
            }
            let index = match finding.severity {
                Severity::Critical => 0,
                Severity::High => 1,
                Severity::Medium => 2,
                Severity::Low => 3,
                Severity::Info => 4,
                Severity::Unknown => 5,
            };
            counts[index] += 1;
        }
        counts
    }
}

// History comparison between two scans (fixed / new / regressions) is computed
// on the renderer, from the same stable `(code, file)` finding key — see
// `compareScans` in `src/workspace/proofcheck2.ts`. Kept in one place rather
// than duplicated here.

/// Closes out scans a previous process abandoned, so no scan is stuck live
/// forever. Findings collected before the stop are kept; no score is invented.
pub fn abandon_live_scans(scans: &mut [ScanRecord], now: u64) -> usize {
    let mut closed = 0;
    for scan in scans.iter_mut().filter(|s| s.status.is_live()) {
        scan.status = ScanStatus::Failed;
        scan.completion_status = ScanCompletionStatus::Failed;
        scan.finished_at = Some(now);
        scan.failure_reason = Some(
            "FlagForge AI stopped while this scan was running, so it ends here rather than pretending to continue.".to_string(),
        );
        closed += 1;
    }
    closed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};

    fn profile() -> ProjectProfile {
        ProjectProfile {
            project_type: ProjectType::WebApp,
            frameworks: vec!["React".into()],
            languages: vec!["TypeScript".into()],
            package_managers: vec!["npm".into()],
            has_backend: true,
            has_frontend: true,
            has_database: false,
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

    fn finding(
        code: &str,
        category: Category,
        severity: Severity,
        status: FindingStatus,
    ) -> Finding {
        Finding {
            id: String::new(),
            code: code.into(),
            category,
            title: format!("finding {code}"),
            description: "desc".into(),
            severity,
            severity_source: SeveritySource::Estimated,
            confidence: 90,
            status,
            triage: Triage::Open,
            file: Some(format!("src/{code}.ts")),
            start_line: Some(10),
            end_line: None,
            cwe_id: None,
            owasp_category: None,
            cve_ids: vec![],
            known_exploited: false,
            scanner_source: None,
            affected_component: None,
            fixed_version: None,
            dependency_scope: None,
            advisory_source: None,
            recommendation: "fix it".into(),
            detected_by: "test".into(),
            evidence: vec![],
            verification: None,
            created_at: 1,
        }
    }

    fn all_stages() -> EvaluatedStages {
        EvaluatedStages {
            build: true,
            tests: true,
            runtime: true,
            functionality: true,
            security: true,
            configuration: true,
            maintainability: true,
        }
    }

    #[test]
    fn clean_scan_is_ready_to_launch() {
        let breakdown = score(&[], &all_stages(), ScanMode::Full);
        assert_eq!(breakdown.launch_score, 100);
        assert_eq!(breakdown.security_score, Some(100));
        assert_eq!(breakdown.verdict, Verdict::ReadyToLaunch);
    }

    #[test]
    fn confirmed_unknown_severity_prevents_a_positive_launch_verdict() {
        let mut unknown = finding(
            "unrated-advisory",
            Category::Dependency,
            Severity::Unknown,
            FindingStatus::Confirmed,
        );
        unknown.confidence = 95;
        let stages = EvaluatedStages {
            build: true,
            tests: true,
            runtime: true,
            functionality: true,
            security: true,
            configuration: true,
            maintainability: true,
        };
        let result = score(&[unknown], &stages, ScanMode::Full);
        assert_eq!(result.verdict, Verdict::Inconclusive);
    }

    #[test]
    fn a_confirmed_critical_blocks() {
        let findings = vec![finding(
            "sqli",
            Category::Backend,
            Severity::Critical,
            FindingStatus::Confirmed,
        )];
        let breakdown = score(&findings, &all_stages(), ScanMode::Full);
        assert_eq!(breakdown.verdict, Verdict::BlockedByCritical);
        assert!(breakdown.launch_score < 100);
    }

    #[test]
    fn a_likely_critical_affects_score_without_becoming_a_confirmed_block() {
        let findings = vec![finding(
            "heuristic",
            Category::StaticSecurity,
            Severity::Critical,
            FindingStatus::Likely,
        )];
        let breakdown = score(&findings, &all_stages(), ScanMode::Full);
        assert_eq!(breakdown.verdict, Verdict::ReadyWithWarnings);
        assert!(breakdown.launch_score < 100);
        assert!(breakdown.security_score.is_some_and(|score| score < 100));
    }

    #[test]
    fn deterministic_source_flow_and_control_evidence_produces_high_confidence() {
        let mut f = finding(
            "taint",
            Category::StaticSecurity,
            Severity::High,
            FindingStatus::Detected,
        );
        f.evidence = vec![
            Evidence {
                kind: EvidenceKind::StaticCode.as_str().into(),
                source: "src/app.ts:4".into(),
                detail: "source".into(),
                at: 1,
            },
            Evidence {
                kind: EvidenceKind::DataFlow.as_str().into(),
                source: "src/app.ts:4".into(),
                detail: "source -> sink".into(),
                at: 1,
            },
            Evidence {
                kind: EvidenceKind::ControlFlow.as_str().into(),
                source: "src/app.ts:4".into(),
                detail: "reachable".into(),
                at: 1,
            },
        ];
        assert_eq!(status_from_evidence(&f), FindingStatus::HighConfidence);
    }

    #[test]
    fn runtime_observation_without_expected_behavior_is_not_confirmation() {
        let mut f = finding(
            "runtime-observation",
            Category::Authorization,
            Severity::High,
            FindingStatus::Detected,
        );
        f.evidence = vec![Evidence {
            kind: EvidenceKind::Runtime.as_str().into(),
            source: "GET /".into(),
            detail: "status=200 observed=ok".into(),
            at: 1,
        }];
        assert_ne!(status_from_evidence(&f), FindingStatus::Confirmed);
    }

    #[test]
    fn incomplete_coverage_reduces_a_clean_score_transparently() {
        let full = score_with_coverage(&[], &all_stages(), ScanMode::Full, Some(100));
        let partial = score_with_coverage(&[], &all_stages(), ScanMode::Full, Some(40));
        assert_eq!(full.launch_score, 100);
        assert!(partial.launch_score < full.launch_score);
        assert!(partial.coverage_penalty > 0);
        assert_eq!(partial.coverage_pct, Some(40));
    }

    #[test]
    fn low_confidence_finding_does_not_score() {
        let mut f = finding(
            "maybe",
            Category::Backend,
            Severity::High,
            FindingStatus::Confirmed,
        );
        f.confidence = 30;
        let breakdown = score(&[f], &all_stages(), ScanMode::Full);
        // Below the 40 confidence floor: no penalty at all.
        assert_eq!(breakdown.launch_score, 100);
    }

    #[test]
    fn unconfirmed_finding_does_not_score() {
        let f = finding(
            "hunch",
            Category::StaticSecurity,
            Severity::Critical,
            FindingStatus::Unconfirmed,
        );
        let breakdown = score(&[f], &all_stages(), ScanMode::Full);
        assert_eq!(breakdown.launch_score, 100);
        assert_eq!(breakdown.verdict, Verdict::ReadyToLaunch);
    }

    #[test]
    fn triaged_false_positive_stops_counting() {
        let mut f = finding(
            "fp",
            Category::Secret,
            Severity::Critical,
            FindingStatus::Confirmed,
        );
        f.triage = Triage::FalsePositive;
        let breakdown = score(&[f], &all_stages(), ScanMode::Full);
        assert_eq!(breakdown.verdict, Verdict::ReadyToLaunch);
        assert_eq!(breakdown.security_score, Some(100));
    }

    #[test]
    fn skipped_security_stage_is_not_scored_100() {
        let mut stages = all_stages();
        stages.security = false;
        let breakdown = score(&[], &stages, ScanMode::Full);
        let security = breakdown
            .categories
            .iter()
            .find(|c| c.category == ScoreCategory::Security)
            .unwrap();
        assert_eq!(security.score, None);
    }

    #[test]
    fn security_weight_follows_mode() {
        let full = score(&[], &all_stages(), ScanMode::Full);
        let quick = score(&[], &all_stages(), ScanMode::Quick);
        let sec_full = full
            .categories
            .iter()
            .find(|c| c.category == ScoreCategory::Security)
            .unwrap();
        let sec_quick = quick
            .categories
            .iter()
            .find(|c| c.category == ScoreCategory::Security)
            .unwrap();
        assert_eq!(sec_full.weight_pct, 25);
        assert_eq!(sec_quick.weight_pct, 10);
    }

    #[test]
    fn dedupe_does_not_merge_distinct_advisories_with_same_code_and_file() {
        let mut a = finding(
            "dep-cve",
            Category::Dependency,
            Severity::High,
            FindingStatus::Confirmed,
        );
        a.file = Some("package-lock.json".into());
        a.cve_ids = vec!["CVE-1".into()];
        let mut b = finding(
            "dep-cve",
            Category::Dependency,
            Severity::Critical,
            FindingStatus::Confirmed,
        );
        b.file = Some("package-lock.json".into());
        b.cve_ids = vec!["CVE-2".into()];
        let merged = finalize(vec![a, b]);
        assert_eq!(merged.len(), 2);
        assert_ne!(merged[0].id, merged[1].id);
    }

    #[test]
    fn dedupe_merges_same_advisory_and_component_without_escalating_estimated_severity() {
        let mut a = finding(
            "dep-cve",
            Category::Dependency,
            Severity::High,
            FindingStatus::Confirmed,
        );
        a.file = Some("package-lock.json".into());
        a.cve_ids = vec!["CVE-2026-1234".into()];
        a.affected_component = Some("left-pad@1.0.0".into());
        a.confidence = 95;
        let mut b = a.clone();
        b.severity = Severity::Critical;
        b.confidence = 80;
        b.detected_by = "another detector".into();
        let merged = finalize(vec![a, b]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].severity, Severity::High);
        assert_eq!(merged[0].confidence, 80);
        assert!(merged[0].detected_by.contains("another detector"));
    }

    #[test]
    fn dedupe_keeps_distinct_rules_even_when_file_line_and_cwe_match() {
        let mut static_report = finding(
            "auth-static",
            Category::Authorization,
            Severity::High,
            FindingStatus::Detected,
        );
        static_report.file = Some("src/auth.ts".into());
        static_report.cwe_id = Some("CWE-862".into());
        static_report.title = "Missing authorization".into();
        let mut runtime_report = finding(
            "runtime-authz",
            Category::Authorization,
            Severity::Critical,
            FindingStatus::Confirmed,
        );
        runtime_report.file = Some("src/auth.ts".into());
        runtime_report.cwe_id = Some("CWE-862".into());
        runtime_report.title = "Authorization missing at route".into();
        let merged = finalize(vec![static_report, runtime_report]);
        assert_eq!(merged.len(), 2);
        assert!(merged
            .iter()
            .any(|finding| finding.code == "auth-static"
                && finding.status == FindingStatus::Detected));
        assert!(merged
            .iter()
            .any(|finding| finding.code == "runtime-authz"
                && finding.status == FindingStatus::Confirmed));
    }

    #[test]
    fn static_and_runtime_evidence_correlate_across_fileless_runtime_reports() {
        let mut static_report = finding(
            "auth-static",
            Category::Authorization,
            Severity::High,
            FindingStatus::Likely,
        );
        static_report.file = Some("src/routes.ts".into());
        static_report.start_line = Some(4);
        static_report.cwe_id = Some("CWE-639".into());
        static_report.affected_component = Some("GET /users/:id".into());
        static_report.evidence = vec![Evidence {
            kind: EvidenceKind::DataFlow.as_str().into(),
            source: "src/routes.ts:4".into(),
            detail: "GET /users/:id -> database lookup without ownership relationship".into(),
            at: 1,
        }];

        let mut runtime_report = finding(
            "runtime-idor",
            Category::Authorization,
            Severity::High,
            FindingStatus::Confirmed,
        );
        runtime_report.file = None;
        runtime_report.start_line = None;
        runtime_report.cwe_id = Some("CWE-639".into());
        runtime_report.affected_component = Some("GET /users/42".into());
        runtime_report.evidence = vec![Evidence {
            kind: EvidenceKind::Runtime.as_str().into(),
            source: "GET /users/42".into(),
            detail: "status=200 expected=403 observed=another user's resource".into(),
            at: 2,
        }];

        let merged = finalize(vec![static_report, runtime_report]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].status, FindingStatus::Confirmed);
        assert!(merged[0].confidence > 90);
        assert!(merged[0]
            .evidence
            .iter()
            .any(|evidence| evidence.is_kind(EvidenceKind::Runtime)));
    }

    #[test]
    fn numbering_splits_sec_and_bug() {
        let sec = finding(
            "xss",
            Category::StaticSecurity,
            Severity::High,
            FindingStatus::Confirmed,
        );
        let bug = finding(
            "crash",
            Category::Runtime,
            Severity::High,
            FindingStatus::Confirmed,
        );
        let merged = finalize(vec![bug, sec]);
        assert!(merged.iter().any(|f| f.id.starts_with("SEC-")));
        assert!(merged.iter().any(|f| f.id.starts_with("BUG-")));
    }

    #[test]
    fn identical_titles_on_different_lines_remain_distinct() {
        let mut first = finding(
            "unsafe-call",
            Category::StaticSecurity,
            Severity::High,
            FindingStatus::Confirmed,
        );
        first.title = "Unsafe call".into();
        first.file = Some("src/app.ts".into());
        first.start_line = Some(10);
        let mut second = first.clone();
        second.start_line = Some(40);
        let merged = finalize(vec![first, second]);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn repeated_runs_produce_identical_ids_and_order_despite_timestamps_and_input_order() {
        let mut a = finding(
            "unsafe-call",
            Category::StaticSecurity,
            Severity::High,
            FindingStatus::Confirmed,
        );
        a.file = Some("src/a.ts".into());
        a.start_line = Some(12);
        a.created_at = 10;
        let mut b = finding(
            "broken-test",
            Category::Tests,
            Severity::Medium,
            FindingStatus::Confirmed,
        );
        b.file = Some("src/b.ts".into());
        b.start_line = Some(4);
        b.created_at = 20;

        let first = finalize(vec![a.clone(), b.clone()]);
        a.created_at = 9_999;
        b.created_at = 8_888;
        let second = finalize(vec![b, a]);

        assert_eq!(
            first.iter().map(|f| &f.id).collect::<Vec<_>>(),
            second.iter().map(|f| &f.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn three_highs_are_not_ready() {
        let findings: Vec<Finding> = (0..3)
            .map(|i| {
                let mut f = finding(
                    &format!("h{i}"),
                    Category::Api,
                    Severity::High,
                    FindingStatus::Confirmed,
                );
                f.file = Some(format!("src/h{i}.ts"));
                f
            })
            .collect();
        let breakdown = score(&findings, &all_stages(), ScanMode::Full);
        assert_eq!(breakdown.verdict, Verdict::NotReady);
    }

    fn scan_with(findings: Vec<Finding>) -> ScanRecord {
        ScanRecord {
            id: "scan_1".into(),
            workspace_id: "ws_1".into(),
            number: 1,
            mode: ScanMode::Full,
            status: ScanStatus::Complete,
            completion_status: ScanCompletionStatus::Complete,
            profile: profile(),
            started_at: 1,
            finished_at: Some(2),
            stages: vec![],
            timeline: vec![],
            findings: finalize(findings),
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
    fn abandon_closes_live_scans() {
        let mut scans = vec![scan_with(vec![])];
        scans[0].status = ScanStatus::Running;
        let closed = abandon_live_scans(&mut scans, 99);
        assert_eq!(closed, 1);
        assert_eq!(scans[0].status, ScanStatus::Failed);
        assert_eq!(scans[0].finished_at, Some(99));
    }
}
