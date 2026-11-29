//! The hypothesis engine: the loop reasons in hypotheses, not checklists.
//!
//! An [`Observation`] is a fact the loop has established (a signal, a scanner
//! finding, an agent's evidence-backed note). A [`Hypothesis`] is a falsifiable
//! claim about an attack surface, derived from observations. Hypotheses are
//! prioritized by evidence, and only the highest-value ones get an
//! investigation. Rejected and unresolved hypotheses are recorded — a scan
//! that disproves a suspicion is doing its job, and the report shows that work.
//!
//! Nothing here is a fixed vulnerability checklist. Hypotheses come from
//! observations, and the loop generates them dynamically from the surface
//! model and the evidence collected so far.

use serde::{Deserialize, Serialize};

use super::scan::Severity;

/// A fact the loop has established. Always evidence-backed: a file signal, a
/// scanner result, or an agent observation that cites a real source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    /// Stable id: `obs-001`, …
    pub id: String,
    /// What was observed, one concise sentence.
    pub summary: String,
    /// Where the evidence lives: file path, scanner name, agent role.
    pub source: String,
    /// The surface node id this observation concerns, if any.
    #[serde(default)]
    pub surface_id: Option<String>,
    pub at: u64,
}

/// A falsifiable security claim. Status moves Proposed → Investigating →
/// Confirmed/Rejected/Unresolved. A hypothesis is *never* a finding on its
/// own: it only becomes evidence for a finding once an investigation supports
/// it (see [`super::investigation`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hypothesis {
    /// Stable id: `H-001`, …
    pub id: String,
    /// The falsifiable claim, one or two sentences.
    pub statement: String,
    /// The surface node id this hypothesis targets.
    pub surface_id: String,
    /// The observation id(s) that seeded it.
    #[serde(default)]
    pub from_observations: Vec<String>,
    /// 0–100, evidence-driven priority (see [`prioritize`]).
    pub priority: u8,
    /// Best-estimate severity if confirmed — used for prioritization, never
    /// for the final score.
    pub potential_severity: Severity,
    pub status: HypothesisStatus,
    /// Why it was resolved, when it was.
    #[serde(default)]
    pub resolution: Option<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HypothesisStatus {
    Proposed,
    Investigating,
    Confirmed,
    Rejected,
    Unresolved,
}

impl HypothesisStatus {
    /// Whether the hypothesis reached a terminal state. Used by the loop and
    /// the coverage report to count what was actually settled.
    #[allow(dead_code)]
    pub fn is_resolved(self) -> bool {
        matches!(
            self,
            HypothesisStatus::Confirmed | HypothesisStatus::Rejected | HypothesisStatus::Unresolved
        )
    }
    pub fn is_open(self) -> bool {
        matches!(
            self,
            HypothesisStatus::Proposed | HypothesisStatus::Investigating
        )
    }
}

/// The deterministic rules that turn a signal into a hypothesis seed. These
/// are *seeds*, not a checklist: they exist so the loop starts from real
/// observations, and every one of them can be dropped by prioritization or
/// refuted by investigation.
pub fn hypothesis_from_signal(
    signal: &super::surface::Signal,
    surface_id: &str,
    observation_id: &str,
    at: u64,
) -> Option<Hypothesis> {
    let statement = signal.hypothesis_seed()?;
    let potential_severity = match signal.kind.as_str() {
        "upload" | "auth" | "db" | "eval" | "exec" | "deserialize" | "external-http" => {
            Severity::High
        }
        "file-op" | "secret" => Severity::High,
        _ => Severity::Medium,
    };
    Some(Hypothesis {
        id: String::new(),
        statement: statement.to_string(),
        surface_id: surface_id.to_string(),
        from_observations: vec![observation_id.to_string()],
        priority: 0,
        potential_severity,
        status: HypothesisStatus::Proposed,
        resolution: None,
        created_at: at,
    })
}

/// Deterministic hypothesis seeds derived from the surface model itself —
/// surfaces that almost always warrant a look, but only created when the
/// surface actually exists in the model (so an app without auth never gets an
/// auth hypothesis).
pub fn hypotheses_from_surface(
    model: &super::surface::AttackSurfaceModel,
    at: u64,
) -> Vec<Hypothesis> {
    let mut out = Vec::new();
    for node in &model.nodes {
        let seed: Option<&'static str> = match node.kind {
            super::surface::SurfaceKind::Authentication => Some(
                "Authentication may be bypassable, missing on some routes, or trust client-supplied identity.",
            ),
            super::surface::SurfaceKind::Authorization => Some(
                "Object-level and function-level authorization may not be enforced server-side.",
            ),
            super::surface::SurfaceKind::Uploads => Some(
                "The upload/download path may not enforce type, size, storage location, or access control.",
            ),
            super::surface::SurfaceKind::ExternalServices => Some(
                "Calls to external services may accept user-influenced destinations (SSRF) or leak credentials.",
            ),
            super::surface::SurfaceKind::AiLlm => Some(
                "The AI/LLM integration may be exposed to prompt injection or over-privileged tool access.",
            ),
            super::surface::SurfaceKind::Database => Some(
                "Database access may concatenate untrusted input into queries instead of using bound parameters.",
            ),
            super::surface::SurfaceKind::WebSockets => Some(
                "The WebSocket surface may lack origin validation or authentication.",
            ),
            super::surface::SurfaceKind::BackgroundWorkers => Some(
                "Background workers may process untrusted input without the same validation as request paths.",
            ),
            super::surface::SurfaceKind::Cli => Some(
                "The CLI may mishandle untrusted arguments or environment input.",
            ),
            super::surface::SurfaceKind::SensitiveOperations => Some(
                "A sensitive operation may be reachable without adequate checks.",
            ),
            _ => None,
        };
        if let Some(statement) = seed {
            out.push(Hypothesis {
                id: String::new(),
                statement: statement.to_string(),
                surface_id: node.id.clone(),
                from_observations: vec![],
                priority: 0,
                potential_severity: Severity::Medium,
                status: HypothesisStatus::Proposed,
                resolution: None,
                created_at: at,
            });
        }
    }
    out
}

/// A newly proposed hypothesis from an agent's structured output, before it
/// is validated and assigned an id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedHypothesis {
    pub statement: String,
    pub surface_id: String,
    /// Optional kind for a genuinely new surface discovered while following a
    /// branch. The backend resolves it through `SurfaceKind::from_label` before
    /// adding a node; unknown kinds are discarded.
    #[serde(default)]
    pub surface_kind: Option<super::surface::SurfaceKind>,
    /// 0–100 confidence the hypothesis is worth investigating.
    pub confidence: u8,
    /// `critical | high | medium | low`.
    pub severity: String,
}

/* --- prioritization --- */

/// Evidence-driven priority, 0–100. Higher is investigated first.
///
/// The score is a weighted combination of:
/// - potential severity (a critical exploit outranks a cosmetic one),
/// - surface confidence (a surface discovery is sure about is worth more),
/// - whether the surface has already been investigated (don't burn budget
///   re-treading covered ground),
/// - how many observations support it (more evidence, higher priority).
pub fn prioritize(hypothesis: &Hypothesis, model: &super::surface::AttackSurfaceModel) -> u8 {
    let severity_weight = match hypothesis.potential_severity {
        Severity::Critical => 40,
        Severity::High => 30,
        Severity::Medium => 20,
        Severity::Low => 10,
        Severity::Info => 5,
        Severity::Unknown => 0,
    };
    let node = model.node(&hypothesis.surface_id);
    let confidence = node.map(|n| n.confidence).unwrap_or(50);
    let confidence_weight = (confidence as u16 * 30 / 100) as u8;
    let already_investigated = node.map(|n| n.is_investigated()).unwrap_or(false);
    let freshness_weight = if already_investigated { 10 } else { 25 };
    let evidence_weight = (hypothesis.from_observations.len().min(3) as u8) * 5;

    (severity_weight + confidence_weight + freshness_weight + evidence_weight).min(100)
}

/// Sorts hypotheses best-first for investigation. Deterministic: ties break
/// by id for stable ordering.
pub fn ranked(hypotheses: &mut [Hypothesis]) {
    hypotheses.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
}

/// Assigns sequential ids to a set of hypotheses (`H-001`, …). Order is the
/// caller's — seeds usually come in surface order, agent proposals appended.
pub fn assign_ids(hypotheses: &mut [Hypothesis], start: usize) {
    for (index, hypothesis) in hypotheses.iter_mut().enumerate() {
        let n = start + index + 1;
        hypothesis.id = format!("H-{n:03}");
    }
}

/// Deduplicates hypotheses by (surface_id, statement): the same claim about
/// the same surface is one hypothesis, with observations unioned. Keeps the
/// first occurrence's id.
pub fn dedupe(hypotheses: Vec<Hypothesis>) -> Vec<Hypothesis> {
    let mut merged: Vec<Hypothesis> = Vec::new();
    for hypothesis in hypotheses {
        match merged.iter_mut().find(|existing| {
            existing.surface_id == hypothesis.surface_id
                && existing.statement == hypothesis.statement
        }) {
            Some(existing) => {
                for obs in &hypothesis.from_observations {
                    if !existing.from_observations.contains(obs) {
                        existing.from_observations.push(obs.clone());
                    }
                }
                existing.priority = existing.priority.max(hypothesis.priority);
            }
            None => merged.push(hypothesis),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};
    use crate::proofcheck::surface::{model_from_profile, Signal};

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
            has_ai: true,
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
    fn signal_seeds_a_hypothesis() {
        let signal = Signal {
            kind: "upload".into(),
            file: "src/upload.ts".into(),
            detail: "multer".into(),
        };
        let hypothesis = hypothesis_from_signal(&signal, "surface-001", "obs-001", 1).unwrap();
        assert_eq!(hypothesis.surface_id, "surface-001");
        assert_eq!(hypothesis.potential_severity, Severity::High);
        assert!(hypothesis.statement.contains("upload"));
        assert_eq!(hypothesis.status, HypothesisStatus::Proposed);
    }

    #[test]
    fn routes_do_not_seed_hypotheses() {
        let signal = Signal {
            kind: "route".into(),
            file: "src/server.ts".into(),
            detail: "app.get(".into(),
        };
        assert!(hypothesis_from_signal(&signal, "s", "o", 1).is_none());
    }

    #[test]
    fn surface_hypotheses_only_for_existing_surfaces() {
        let model = model_from_profile(&profile(), &[], 1);
        let hypotheses = hypotheses_from_surface(&model, 1);
        // Auth exists → auth hypothesis. Uploads don't → none.
        assert!(hypotheses
            .iter()
            .any(|h| h.statement.contains("Authentication")));
        assert!(!hypotheses.iter().any(|h| h.statement.contains("upload")));
    }

    #[test]
    fn priority_prefers_high_severity_fresh_surfaces() {
        let model = model_from_profile(&profile(), &[], 1);
        let mut high = Hypothesis {
            id: "H-001".into(),
            statement: "critical claim".into(),
            surface_id: model
                .nodes
                .iter()
                .find(|n| n.kind == super::super::surface::SurfaceKind::Authentication)
                .unwrap()
                .id
                .clone(),
            from_observations: vec!["o1".into()],
            priority: 0,
            potential_severity: Severity::Critical,
            status: HypothesisStatus::Proposed,
            resolution: None,
            created_at: 1,
        };
        let mut low = Hypothesis {
            id: "H-002".into(),
            statement: "minor claim".into(),
            surface_id: model
                .nodes
                .iter()
                .find(|n| n.kind == super::super::surface::SurfaceKind::InputSurfaces)
                .unwrap()
                .id
                .clone(),
            from_observations: vec![],
            priority: 0,
            potential_severity: Severity::Low,
            status: HypothesisStatus::Proposed,
            resolution: None,
            created_at: 1,
        };
        high.priority = prioritize(&high, &model);
        low.priority = prioritize(&low, &model);
        assert!(high.priority > low.priority);
    }

    #[test]
    fn investigated_surfaces_rank_lower_for_freshness() {
        let mut model = model_from_profile(&profile(), &[], 1);
        let id = model
            .nodes
            .iter()
            .find(|n| n.kind == super::super::surface::SurfaceKind::Authentication)
            .unwrap()
            .id
            .clone();
        let h = Hypothesis {
            id: "H-001".into(),
            statement: "claim".into(),
            surface_id: id.clone(),
            from_observations: vec![],
            priority: 0,
            potential_severity: Severity::High,
            status: HypothesisStatus::Proposed,
            resolution: None,
            created_at: 1,
        };
        let fresh = prioritize(&h, &model);
        model.mark_investigated(&id);
        let stale = prioritize(&h, &model);
        assert!(fresh > stale, "investigated surface should rank lower");
    }

    #[test]
    fn dedupe_merges_same_claim_on_same_surface() {
        let a = Hypothesis {
            id: "H-001".into(),
            statement: "same claim".into(),
            surface_id: "s1".into(),
            from_observations: vec!["o1".into()],
            priority: 50,
            potential_severity: Severity::High,
            status: HypothesisStatus::Proposed,
            resolution: None,
            created_at: 1,
        };
        let mut b = a.clone();
        b.id = "H-002".into();
        b.from_observations = vec!["o2".into()];
        b.priority = 70;
        let merged = dedupe(vec![a, b]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].id, "H-001");
        assert_eq!(merged[0].from_observations, vec!["o1", "o2"]);
        assert_eq!(merged[0].priority, 70);
    }

    #[test]
    fn assign_ids_number_in_order() {
        let a = Hypothesis {
            id: String::new(),
            statement: "a".into(),
            surface_id: "s1".into(),
            from_observations: vec![],
            priority: 0,
            potential_severity: Severity::Low,
            status: HypothesisStatus::Proposed,
            resolution: None,
            created_at: 1,
        };
        let b = a.clone();
        let mut list = vec![a, b];
        assign_ids(&mut list, 0);
        assert_eq!(list[0].id, "H-001");
        assert_eq!(list[1].id, "H-002");
    }
}
