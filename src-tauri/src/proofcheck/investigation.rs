//! The investigation state machine: the evolving record of an autonomous
//! adversarial investigation.
//!
//! [`InvestigationState`] is the single source of truth the loop reads and
//! writes every iteration. It holds the attack-surface model, the
//! observations and hypotheses, the investigations that actually ran, the
//! branches those investigations opened, the budget, and the phase. It
//! answers the two questions that decide whether the loop continues:
//! "what is worth investigating next?" and "is the attack surface
//! sufficiently exhausted to stop?"
//!
//! This module owns the shapes and the pure decisions (stop conditions,
//! coverage, next-investigation selection, failure bookkeeping). The loop
//! itself lives in [`super::adversary`]; everything side-effecting goes
//! through a host.

use serde::{Deserialize, Serialize};

use super::hypothesis::{self, Hypothesis, HypothesisStatus, Observation};
use super::scan::{Finding, Severity};
use super::surface::{AttackSurfaceModel, SurfaceCoverage, SurfaceKind};

/// The phases the loop moves through. Reported to the UI so the user sees
/// what the engine is doing rather than a blank "scanning".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InvestigationPhase {
    Initializing,
    Discovering,
    Hypothesizing,
    Investigating,
    Validating,
    Reviewing,
    Complete,
}

impl InvestigationPhase {
    pub fn label(self) -> &'static str {
        match self {
            InvestigationPhase::Initializing => "Initializing",
            InvestigationPhase::Discovering => "Mapping attack surface",
            InvestigationPhase::Hypothesizing => "Generating hypotheses",
            InvestigationPhase::Investigating => "Investigating",
            InvestigationPhase::Validating => "Validating findings",
            InvestigationPhase::Reviewing => "Reviewing",
            InvestigationPhase::Complete => "Complete",
        }
    }
}

/// Why the loop stopped. The final report must say why, so "done" never just
/// means "the checklist finished".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StopReason {
    /// The investigation budget (investigations or time) ran out.
    BudgetExhausted,
    /// Coverage reached the target and no high-value hypothesis remains.
    CoverageTargetMet,
    /// No new meaningful hypotheses could be generated.
    NoNewHypotheses,
    /// Every open hypothesis is on a surface already deeply investigated.
    LowValueRemaining,
    /// The user cancelled.
    Cancelled,
}

impl StopReason {
    pub fn describe(self) -> &'static str {
        match self {
            StopReason::BudgetExhausted => {
                "The investigation budget was exhausted before every surface was covered."
            }
            StopReason::CoverageTargetMet => {
                "Attack-surface coverage reached the target and no high-value hypothesis remained open."
            }
            StopReason::NoNewHypotheses => {
                "No new meaningful hypotheses could be generated from the evidence."
            }
            StopReason::LowValueRemaining => {
                "The remaining open hypotheses were on surfaces already deeply investigated."
            }
            StopReason::Cancelled => "The investigation was cancelled.",
        }
    }
}

/// One investigation that actually ran: a hypothesis, an assigned agent, the
/// evidence it produced, and its outcome. Failure is recorded, never hidden.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Investigation {
    /// Stable id: `INV-001`, …
    pub id: String,
    pub hypothesis_id: String,
    /// Surface the hypothesis targeted.
    pub surface_id: String,
    /// The agent role that ran it, e.g. "API Investigator".
    pub agent: String,
    /// The prompt the agent received (bounded, redacted).
    pub prompt: String,
    /// Observations the agent reported back (evidence-backed).
    pub observations: Vec<Observation>,
    /// Findings the agent produced (still `Detected`; verification decides).
    pub findings: Vec<Finding>,
    /// Whether the investigation itself succeeded, failed, or timed out.
    pub outcome: InvestigationOutcome,
    /// Human reason when it failed.
    #[serde(default)]
    pub failure: Option<String>,
    pub at: u64,
    #[serde(default)]
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InvestigationOutcome {
    Completed,
    Failed,
    TimedOut,
}

/// A branch in the investigation tree. Branches are opened when an
/// investigation discovers a new attack path; they are how the loop follows
/// discoveries instead of re-running a fixed sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestigationBranch {
    /// Stable id: `B-001`, …
    pub id: String,
    /// The hypothesis that opened this branch.
    pub parent_hypothesis_id: String,
    /// The surface the branch explores.
    pub surface_id: String,
    /// Short description of the new attack path.
    pub description: String,
    pub at: u64,
    /// Whether this branch produced any findings.
    #[serde(default)]
    pub yielded_findings: bool,
}

/// The budget that bounds an investigation. Both ceilings are enforced by the
/// loop; exceeding either is a real stop condition, not a soft suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestigationBudget {
    /// Maximum number of investigations to run.
    pub max_investigations: u32,
    /// Maximum wall-clock budget in milliseconds.
    pub max_duration_ms: u64,
    /// Maximum depth of investigation branches.
    pub max_depth: u32,
}

/// The full state of one autonomous investigation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestigationState {
    pub phase: InvestigationPhase,
    pub budget: InvestigationBudget,
    /// When the investigation started (epoch ms).
    pub started_at: u64,
    pub surface: AttackSurfaceModel,
    pub observations: Vec<Observation>,
    pub hypotheses: Vec<Hypothesis>,
    pub investigations: Vec<Investigation>,
    pub branches: Vec<InvestigationBranch>,
    /// The running count of investigations executed (budget tracking).
    pub investigations_run: u32,
    /// The stop reason, set exactly once when the loop ends.
    #[serde(default)]
    pub stop_reason: Option<StopReason>,
    /// The target coverage threshold (0–100) the loop aims for.
    pub coverage_target_pct: u8,
    /// The audit log of every tool call the loop made.
    #[serde(default)]
    pub audit: super::tools::ToolAuditLog,
}

impl InvestigationState {
    pub fn new(budget: InvestigationBudget, started_at: u64, coverage_target_pct: u8) -> Self {
        Self {
            phase: InvestigationPhase::Initializing,
            budget,
            started_at,
            surface: AttackSurfaceModel::default(),
            observations: Vec::new(),
            hypotheses: Vec::new(),
            investigations: Vec::new(),
            branches: Vec::new(),
            investigations_run: 0,
            stop_reason: None,
            coverage_target_pct,
            audit: super::tools::ToolAuditLog::default(),
        }
    }

    /* --- observations --- */

    pub fn add_observation(
        &mut self,
        summary: &str,
        source: &str,
        surface_id: Option<&str>,
        at: u64,
    ) -> String {
        let id = format!("obs-{:03}", self.observations.len() + 1);
        self.observations.push(Observation {
            id: id.clone(),
            summary: crate::credentials::redact(summary),
            source: source.to_string(),
            surface_id: surface_id.map(str::to_string),
            at,
        });
        id
    }

    /// Records a deterministic signal as an observation and seeds a
    /// hypothesis from it when one is warranted.
    pub fn ingest_signal(&mut self, signal: &super::surface::Signal, at: u64) {
        let surface_id = signal
            .surface_kind()
            .map(|kind| {
                self.surface
                    .upsert(kind, kind.label(), &signal.file, 80, at)
            })
            .unwrap_or_else(|| "surface-001".to_string());
        let obs_id = self.add_observation(
            &format!("{} in {}", signal.kind, signal.file),
            &signal.file,
            Some(&surface_id),
            at,
        );
        if let Some(h) = hypothesis::hypothesis_from_signal(signal, &surface_id, &obs_id, at) {
            // Several files can raise the same claim (two secret-looking
            // values, two query sites). The same statement about the same
            // surface is one hypothesis — investigating it twice would
            // waste budget and double-report.
            let exists = self.hypotheses.iter().any(|existing| {
                existing.surface_id == h.surface_id && existing.statement == h.statement
            });
            if !exists {
                self.hypotheses.push(h);
            }
        }
    }

    /* --- hypotheses --- */

    /// Turns a deterministic scanner result into an observation and a
    /// reachability hypothesis. Scanner output is evidence, not the complete
    /// investigation: the loop may now spend budget tracing whether the issue
    /// affects this application.
    pub fn ingest_finding(&mut self, finding: &Finding, at: u64) {
        let kind = match finding.category {
            super::scan::Category::Authentication => SurfaceKind::Authentication,
            super::scan::Category::Authorization => SurfaceKind::Authorization,
            super::scan::Category::Database => SurfaceKind::Database,
            super::scan::Category::Api => SurfaceKind::Api,
            super::scan::Category::Infrastructure => SurfaceKind::Infrastructure,
            super::scan::Category::AiSecurity => SurfaceKind::AiLlm,
            super::scan::Category::Secret | super::scan::Category::Configuration => {
                SurfaceKind::Configuration
            }
            _ => SurfaceKind::Application,
        };
        let surface_id = self.surface.upsert(
            kind,
            kind.label(),
            finding
                .file
                .as_deref()
                .unwrap_or(finding.detected_by.as_str()),
            70,
            at,
        );
        let observation_id = self.add_observation(
            &format!("{} reported by {}", finding.title, finding.detected_by),
            finding
                .file
                .as_deref()
                .unwrap_or(finding.detected_by.as_str()),
            Some(&surface_id),
            at,
        );
        let statement = format!(
            "The reported {} may be reachable and materially affect the application; investigate its data flow and exposure.",
            finding.title
        );
        if !self.hypotheses.iter().any(|hypothesis| {
            hypothesis.surface_id == surface_id && hypothesis.statement == statement
        }) {
            self.hypotheses.push(Hypothesis {
                id: String::new(),
                statement,
                surface_id,
                from_observations: vec![observation_id],
                priority: 0,
                potential_severity: finding.severity,
                status: HypothesisStatus::Proposed,
                resolution: None,
                created_at: at,
            });
        }
    }

    /// Generates surface-derived hypotheses for surfaces that have none yet,
    /// dedupes, assigns ids and priorities. Called each loop iteration so new
    /// surfaces discovered mid-run get hypotheses too.
    ///
    /// A surface only gets one seed: once a hypothesis about it exists — open,
    /// confirmed, rejected or unresolved — it is not re-seeded, so a resolved
    /// investigation never respawns an identical hypothesis forever.
    pub fn refresh_hypotheses(&mut self, at: u64) {
        let mut seeds = hypothesis::hypotheses_from_surface(&self.surface, at);
        seeds.retain(|seed| {
            !self
                .hypotheses
                .iter()
                .any(|h| h.surface_id == seed.surface_id)
        });
        if seeds.is_empty() {
            return;
        }
        // A surface's own severity feeds its hypothesis's potential severity,
        // so prioritization reflects the surface, not a fixed default.
        for seed in &mut seeds {
            seed.potential_severity = self
                .surface
                .node(&seed.surface_id)
                .map(|node| severity_for_surface(node.kind))
                .unwrap_or(Severity::Medium);
        }
        let start = next_hypothesis_number(&self.hypotheses);
        hypothesis::assign_ids(&mut seeds, start);
        for seed in seeds {
            let mut seed = seed;
            seed.priority = hypothesis::prioritize(&seed, &self.surface);
            self.hypotheses.push(seed);
        }
        hypothesis::ranked(&mut self.hypotheses);
    }

    /// Adds hypotheses proposed by an investigation agent, deduplicated
    /// against what already exists, then re-prioritizes. Existing ids are
    /// never renumbered — branches and investigations reference them.
    #[allow(clippy::question_mark)] // the three-way surface choice reads clearer as written
    pub fn add_proposed_hypotheses(
        &mut self,
        proposed: Vec<super::hypothesis::ProposedHypothesis>,
        parent_hypothesis_id: &str,
        at: u64,
    ) {
        // A proposed hypothesis without a surface of its own inherits the
        // parent's *surface* — never the parent hypothesis id, which no
        // surface node carries.
        let parent_surface_id = self
            .hypotheses
            .iter()
            .find(|h| h.id == parent_hypothesis_id)
            .map(|h| h.surface_id.clone());
        let mut fresh: Vec<Hypothesis> = proposed
            .into_iter()
            .filter_map(|item| {
                let surface_id = if item.surface_id.is_empty() {
                    if let Some(kind) = item.surface_kind {
                        self.surface.upsert(
                            kind,
                            kind.label(),
                            &format!("branch from {parent_hypothesis_id}"),
                            item.confidence.min(80),
                            at,
                        )
                    } else {
                        parent_surface_id
                            .clone()
                            .unwrap_or_else(|| parent_hypothesis_id.to_string())
                    }
                } else if self.surface.node(&item.surface_id).is_some() {
                    item.surface_id.clone()
                } else if let Some(kind) = item.surface_kind {
                    self.surface.upsert(
                        kind,
                        kind.label(),
                        &format!("branch from {parent_hypothesis_id}"),
                        item.confidence.min(80),
                        at,
                    )
                } else {
                    // An agent may not smuggle an arbitrary node id into the
                    // model. Without a known id or an allowlisted kind the
                    // proposal is malformed and is discarded.
                    return None;
                };
                let mut h = Hypothesis {
                    id: String::new(),
                    statement: item.statement.clone(),
                    surface_id,
                    from_observations: vec![parent_hypothesis_id.to_string()],
                    priority: 0,
                    potential_severity: severity_from_label(&item.severity),
                    status: HypothesisStatus::Proposed,
                    resolution: None,
                    created_at: at,
                };
                h.priority = hypothesis::prioritize(&h, &self.surface);
                Some(h)
            })
            .collect();
        // Dedupe the batch, then drop anything already present.
        let merged_batch = hypothesis::dedupe(std::mem::take(&mut fresh));
        for h in merged_batch {
            let exists = self.hypotheses.iter().any(|existing| {
                existing.surface_id == h.surface_id && existing.statement == h.statement
            });
            if !exists {
                self.hypotheses.push(h);
            }
        }
        // Ids are assigned only to the new (empty-id) hypotheses, continuing
        // after the highest existing number — renumbering everything would
        // break the branch and investigation references to old ids.
        let mut counter = next_hypothesis_number(&self.hypotheses);
        for h in self.hypotheses.iter_mut() {
            if h.id.is_empty() {
                counter += 1;
                h.id = format!("H-{counter:03}");
            }
        }
        hypothesis::ranked(&mut self.hypotheses);
    }

    pub fn open_hypotheses(&self) -> Vec<&Hypothesis> {
        self.hypotheses
            .iter()
            .filter(|h| h.status.is_open())
            .collect()
    }

    /// The highest-priority open hypothesis, or `None` when nothing is worth
    /// investigating next.
    pub fn next_hypothesis(&self) -> Option<&Hypothesis> {
        let mut open = self.open_hypotheses();
        open.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        open.first().copied()
    }

    pub fn hypothesis_mut(&mut self, id: &str) -> Option<&mut Hypothesis> {
        self.hypotheses.iter_mut().find(|h| h.id == id)
    }

    /* --- investigations --- */

    #[allow(clippy::too_many_arguments)]
    pub fn add_investigation(
        &mut self,
        hypothesis_id: &str,
        surface_id: &str,
        agent: &str,
        prompt: &str,
        outcome: InvestigationOutcome,
        failure: Option<String>,
        observations: Vec<Observation>,
        findings: Vec<Finding>,
        at: u64,
        duration_ms: u64,
    ) -> String {
        let id = format!("INV-{:03}", self.investigations.len() + 1);
        self.investigations.push(Investigation {
            id: id.clone(),
            hypothesis_id: hypothesis_id.to_string(),
            surface_id: surface_id.to_string(),
            agent: agent.to_string(),
            prompt: crate::credentials::redact(prompt),
            observations,
            findings,
            outcome,
            failure,
            at,
            duration_ms,
        });
        self.investigations_run += 1;
        id
    }

    /* --- branches --- */

    pub fn add_branch(
        &mut self,
        parent_hypothesis_id: &str,
        surface_id: &str,
        description: &str,
        at: u64,
    ) -> String {
        if let Some(existing) = self.branches.iter().find(|branch| {
            branch.parent_hypothesis_id == parent_hypothesis_id
                && branch.surface_id == surface_id
                && branch.description == description
        }) {
            return existing.id.clone();
        }
        let id = format!("B-{:03}", self.branches.len() + 1);
        self.branches.push(InvestigationBranch {
            id: id.clone(),
            parent_hypothesis_id: parent_hypothesis_id.to_string(),
            surface_id: surface_id.to_string(),
            description: crate::credentials::redact(description),
            at,
            yielded_findings: false,
        });
        id
    }

    /* --- stop conditions --- */

    /// The key decision. Returns `Some(reason)` when the loop should stop.
    ///
    /// This is what makes "done" mean "the attack surface is reasonably
    /// exhausted" rather than "the checklist finished". Budget and
    /// cancellation are hard stops; the rest are evidence-based.
    pub fn should_stop(&self, now: u64, cancelled: bool) -> Option<StopReason> {
        if cancelled {
            return Some(StopReason::Cancelled);
        }
        if self.investigations_run >= self.budget.max_investigations {
            return Some(StopReason::BudgetExhausted);
        }
        if now.saturating_sub(self.started_at) >= self.budget.max_duration_ms {
            return Some(StopReason::BudgetExhausted);
        }
        if self.branch_depth() >= self.budget.max_depth {
            return Some(StopReason::LowValueRemaining);
        }
        match self.next_hypothesis() {
            None => {
                if self.coverage_reached() {
                    Some(StopReason::CoverageTargetMet)
                } else {
                    Some(StopReason::NoNewHypotheses)
                }
            }
            Some(hypothesis)
                if self.coverage_reached()
                    && hypothesis.priority < 30
                    && self
                        .surface
                        .node(&hypothesis.surface_id)
                        .is_some_and(|node| {
                            node.status != super::surface::SurfaceStatus::Discovered
                        }) =>
            {
                Some(StopReason::LowValueRemaining)
            }
            Some(_) => None,
        }
    }

    fn branch_depth(&self) -> u32 {
        self.branches
            .iter()
            .map(|branch| self.hypothesis_depth(&branch.parent_hypothesis_id, &mut Vec::new()))
            .max()
            .unwrap_or(0)
    }

    fn hypothesis_depth(&self, id: &str, seen: &mut Vec<String>) -> u32 {
        if seen.iter().any(|known| known == id) {
            return self.budget.max_depth.saturating_add(1);
        }
        let Some(hypothesis) = self.hypotheses.iter().find(|h| h.id == id) else {
            return 1;
        };
        seen.push(id.to_string());
        hypothesis
            .from_observations
            .iter()
            .find(|parent| self.hypotheses.iter().any(|h| &h.id == *parent))
            .map(|parent| 1 + self.hypothesis_depth(parent, seen))
            .unwrap_or(1)
    }

    /// Whether coverage reached the configured target percentage.
    pub fn coverage_reached(&self) -> bool {
        let cov = self.surface.coverage();
        if cov.discovered == 0 {
            return false;
        }
        let pct = (cov.investigated as f64 / cov.discovered as f64 * 100.0) as u8;
        pct >= self.coverage_target_pct
    }

    pub fn coverage(&self) -> SurfaceCoverage {
        self.surface.coverage()
    }

    /// The counts the report shows: how much was actually investigated.
    pub fn summary_counts(&self) -> InvestigationCounts {
        let cov = self.coverage();
        InvestigationCounts {
            surfaces_discovered: cov.discovered,
            surfaces_investigated: cov.investigated,
            surfaces_deep: cov.deeply_investigated,
            surfaces_runtime_validated: cov.runtime_validated,
            surfaces_unresolved: cov.unresolved,
            hypotheses_total: self.hypotheses.len() as u32,
            hypotheses_confirmed: self
                .hypotheses
                .iter()
                .filter(|h| h.status == HypothesisStatus::Confirmed)
                .count() as u32,
            hypotheses_rejected: self
                .hypotheses
                .iter()
                .filter(|h| h.status == HypothesisStatus::Rejected)
                .count() as u32,
            hypotheses_unresolved: self
                .hypotheses
                .iter()
                .filter(|h| {
                    h.status != HypothesisStatus::Confirmed
                        && h.status != HypothesisStatus::Rejected
                })
                .count() as u32,
            investigations_run: self.investigations_run,
            branches: self.branches.len() as u32,
        }
    }

    /// Whether the model has any surface worth investigating at all. An empty
    /// project produces no hypotheses and stops honestly.
    pub fn has_work(&self) -> bool {
        !self.surface.nodes.is_empty()
    }

    /// The deepest surface kind currently open, for the UI's "current phase"
    /// line.
    pub fn current_surface_label(&self) -> Option<String> {
        self.next_hypothesis()
            .and_then(|h| self.surface.node(&h.surface_id))
            .map(|n| n.kind.label().to_string())
    }
}

/// The compact numbers an investigation reports, for the UI and the final
/// review. These describe investigation coverage, never "how secure" — the
/// wording everywhere is careful about that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvestigationCounts {
    pub surfaces_discovered: u32,
    pub surfaces_investigated: u32,
    pub surfaces_deep: u32,
    pub surfaces_runtime_validated: u32,
    pub surfaces_unresolved: u32,
    pub hypotheses_total: u32,
    pub hypotheses_confirmed: u32,
    pub hypotheses_rejected: u32,
    pub hypotheses_unresolved: u32,
    pub investigations_run: u32,
    pub branches: u32,
}

/// A finding's severity for prioritization, without implying it is real.
pub fn severity_for_surface(kind: SurfaceKind) -> Severity {
    match kind {
        SurfaceKind::Authentication
        | SurfaceKind::Authorization
        | SurfaceKind::Database
        | SurfaceKind::SensitiveOperations
        | SurfaceKind::ExternalServices
        | SurfaceKind::Uploads => Severity::High,
        SurfaceKind::AiLlm | SurfaceKind::WebSockets | SurfaceKind::BackgroundWorkers => {
            Severity::Medium
        }
        _ => Severity::Low,
    }
}

/// Maps an agent-supplied severity label to a [`Severity`], defaulting to
/// Medium when the label is not recognised. Used for prioritization only —
/// the final score never trusts an agent's label without evidence.
pub fn severity_from_label(label: &str) -> Severity {
    Severity::from_label(label).unwrap_or(Severity::Medium)
}

/// The next hypothesis number to use, continuing after the highest existing
/// `H-NNN` id so ids stay stable across the whole investigation.
fn next_hypothesis_number(hypotheses: &[Hypothesis]) -> usize {
    hypotheses
        .iter()
        .filter_map(|h| {
            h.id.strip_prefix("H-")
                .and_then(|n| n.parse::<usize>().ok())
        })
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};
    use crate::proofcheck::surface::{model_from_profile, Signal};

    fn budget() -> InvestigationBudget {
        InvestigationBudget {
            max_investigations: 10,
            max_duration_ms: 60_000,
            max_depth: 3,
        }
    }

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

    #[test]
    fn state_starts_clean_and_counts_work() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.refresh_hypotheses(1);
        assert!(state.has_work());
        assert!(!state.open_hypotheses().is_empty());
        assert!(state.next_hypothesis().is_some());
        let counts = state.summary_counts();
        assert_eq!(counts.surfaces_discovered, state.surface.nodes.len() as u32);
        assert_eq!(counts.hypotheses_total, state.hypotheses.len() as u32);
    }

    #[test]
    fn signals_become_observations_and_seed_hypotheses() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.ingest_signal(
            &Signal {
                kind: "upload".into(),
                file: "src/upload.ts".into(),
                detail: "multer".into(),
            },
            1,
        );
        state.refresh_hypotheses(2);
        assert!(state
            .observations
            .iter()
            .any(|o| o.source == "src/upload.ts"));
        assert!(state
            .hypotheses
            .iter()
            .any(|h| h.statement.contains("upload")));
    }

    #[test]
    fn the_same_claim_from_two_files_is_one_hypothesis() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        // Two files each carry a secret-looking value; both raise the same
        // claim about the Configuration surface.
        state.ingest_signal(
            &Signal {
                kind: "secret".into(),
                file: "src/config.ts".into(),
                detail: "sk-".into(),
            },
            1,
        );
        state.ingest_signal(
            &Signal {
                kind: "secret".into(),
                file: "src/keys.ts".into(),
                detail: "sk-".into(),
            },
            2,
        );
        let claims = state
            .hypotheses
            .iter()
            .filter(|h| h.statement.contains("secret"))
            .count();
        assert_eq!(claims, 1, "one claim, investigated once, not per file");
        // Both observations are kept: evidence merges, claims do not.
        assert!(state
            .observations
            .iter()
            .any(|o| o.source == "src/config.ts"));
        assert!(state.observations.iter().any(|o| o.source == "src/keys.ts"));
    }

    #[test]
    fn refresh_does_not_duplicate_open_hypotheses() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.refresh_hypotheses(1);
        let count = state.hypotheses.len();
        state.refresh_hypotheses(2);
        assert_eq!(
            state.hypotheses.len(),
            count,
            "re-running refresh must not duplicate open hypotheses"
        );
    }

    #[test]
    fn budget_exhaustion_stops_the_loop() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.refresh_hypotheses(1);
        state.investigations_run = state.budget.max_investigations;
        assert_eq!(
            state.should_stop(1, false),
            Some(StopReason::BudgetExhausted)
        );
    }

    #[test]
    fn coverage_target_stops_when_met_with_no_open_hypotheses() {
        let mut state = InvestigationState::new(budget(), 0, 100);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.refresh_hypotheses(1);
        // Mark every surface investigated and retire every hypothesis.
        let surface_ids: Vec<String> = state.surface.nodes.iter().map(|n| n.id.clone()).collect();
        for id in &surface_ids {
            state.surface.mark_investigated(id);
        }
        for h in state.hypotheses.iter_mut() {
            h.status = HypothesisStatus::Rejected;
        }
        assert_eq!(
            state.should_stop(1, false),
            Some(StopReason::CoverageTargetMet)
        );
    }

    #[test]
    fn cancellation_is_a_hard_stop() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.refresh_hypotheses(1);
        assert_eq!(state.should_stop(1, true), Some(StopReason::Cancelled));
    }

    #[test]
    fn empty_project_stops_with_no_new_hypotheses() {
        let state = InvestigationState::new(budget(), 0, 80);
        assert!(!state.has_work());
        // No surface, no open hypotheses, coverage not met → NoNewHypotheses.
        assert_eq!(
            state.should_stop(1, false),
            Some(StopReason::NoNewHypotheses)
        );
    }

    #[test]
    fn investigations_and_branches_are_recorded() {
        let mut state = InvestigationState::new(budget(), 0, 80);
        state.surface = model_from_profile(&profile(), &[], 1);
        state.refresh_hypotheses(1);
        let h = state.next_hypothesis().unwrap().id.clone();
        state.add_investigation(
            &h,
            "surface-001",
            "API Investigator",
            "investigate",
            InvestigationOutcome::Completed,
            None,
            vec![],
            vec![],
            10,
            5,
        );
        state.add_branch(&h, "surface-002", "related endpoint discovered", 11);
        assert_eq!(state.investigations_run, 1);
        assert_eq!(state.branches.len(), 1);
        assert_eq!(state.summary_counts().investigations_run, 1);
        assert_eq!(state.summary_counts().branches, 1);
    }
}
