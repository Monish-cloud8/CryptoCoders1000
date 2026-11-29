//! The scan plan: given a [`ProjectProfile`] and a [`ScanMode`], decide which
//! stages run, which specialized agent owns each, and which stages the mode or
//! profile deliberately leaves out. The Coordinator reads this; it invents
//! nothing. The plan is pure and testable, and it is what keeps Quick honest
//! (few agents, no security-audit claim) and Full comprehensive.

use serde::{Deserialize, Serialize};

use super::discovery::ProjectProfile;
use super::scan::{ScanMode, Stage, StageState};

/// The kinds of stage the orchestrator knows how to run. Each maps to a
/// deterministic step, a scanner, or a specialized agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StageKind {
    Discovery,
    BuildTest,
    Runtime,
    FrontendQa,
    Backend,
    Dependency,
    /// The autonomous adversarial investigation: the loop that replaces the
    /// fixed security checklist stages (Secret, StaticSecurity, Auth,
    /// AiSecurity, RedTeam). What it investigates is decided from evidence,
    /// not from a predefined list.
    Investigation,
    Verification,
    Review,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedStage {
    pub id: String,
    pub label: String,
    pub agent: String,
    pub kind: StageKind,
    /// Whether this stage leans on a Claude agent (vs pure deterministic tools).
    pub uses_agent: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagePlan {
    pub stages: Vec<PlannedStage>,
    /// Human labels of stages a fuller mode would have run.
    pub skipped: Vec<String>,
    pub security_modules: Vec<String>,
}

impl StagePlan {
    /// The initial progress rows, all `Waiting`.
    pub fn initial_stages(&self) -> Vec<Stage> {
        self.stages
            .iter()
            .map(|planned| Stage {
                id: planned.id.clone(),
                label: planned.label.clone(),
                state: StageState::Waiting,
                activity: "Waiting".to_string(),
                findings: 0,
            })
            .collect()
    }

    #[allow(dead_code)] // used by the plan tests that assert per-mode agent ranges
    pub fn agent_count(&self) -> usize {
        self.stages.iter().filter(|s| s.uses_agent).count()
    }
}

fn stage(kind: StageKind, uses_agent: bool) -> PlannedStage {
    let (id, label, agent) = match kind {
        StageKind::Discovery => ("discovery", "Project Discovery", "Coordinator Agent"),
        StageKind::BuildTest => ("build-test", "Build & Tests", "Build & Test Agent"),
        StageKind::Runtime => ("runtime", "Runtime Testing", "Runtime Agent"),
        StageKind::FrontendQa => ("frontend", "Frontend QA", "Frontend QA Agent"),
        StageKind::Backend => ("backend", "Backend Review", "Backend Agent"),
        StageKind::Dependency => (
            "dependency",
            "Dependency Security",
            "Dependency Security Agent",
        ),
        StageKind::Investigation => (
            "investigation",
            "Autonomous Investigation",
            "Investigation Engine",
        ),
        StageKind::Verification => ("verification", "Verification", "Verification Agent"),
        StageKind::Review => ("review", "Final Review", "Coordinator Agent"),
    };
    PlannedStage {
        id: id.to_string(),
        label: label.to_string(),
        agent: agent.to_string(),
        kind,
        uses_agent,
    }
}

/// Builds the plan. Coordinator (Discovery) and Review always run. Build&Test
/// always runs. Everything else is gated on both the mode and the profile.
pub fn build_plan(profile: &ProjectProfile, mode: ScanMode) -> StagePlan {
    let mut stages: Vec<PlannedStage> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();

    // A stage that a fuller mode/profile would run but this one does not is
    // recorded as skipped, so the report can say what it did not check.
    let push_or_skip = |cond: bool,
                        kind: StageKind,
                        uses_agent: bool,
                        stages: &mut Vec<PlannedStage>,
                        skipped: &mut Vec<String>| {
        let planned = stage(kind, uses_agent);
        if cond {
            stages.push(planned);
        } else {
            skipped.push(planned.label);
        }
    };

    // Always: discovery, build & tests.
    stages.push(stage(StageKind::Discovery, true));
    stages.push(stage(StageKind::BuildTest, false));

    let standard_or_full = matches!(mode, ScanMode::Standard | ScanMode::Full);
    let full = matches!(mode, ScanMode::Full);

    // Runtime: Standard and Full.
    push_or_skip(
        standard_or_full,
        StageKind::Runtime,
        true,
        &mut stages,
        &mut skipped,
    );

    // Frontend QA: Standard/Full and a frontend exists.
    push_or_skip(
        standard_or_full && profile.has_frontend,
        StageKind::FrontendQa,
        true,
        &mut stages,
        &mut skipped,
    );

    // Backend: Standard/Full and a backend exists.
    push_or_skip(
        standard_or_full && (profile.has_backend || profile.has_api),
        StageKind::Backend,
        true,
        &mut stages,
        &mut skipped,
    );

    // Dependency security: baseline from Standard, deep in Full. Runs whenever
    // there are manifests to scan (deterministic tool, no agent).
    push_or_skip(
        standard_or_full && !profile.manifests.is_empty(),
        StageKind::Dependency,
        false,
        &mut stages,
        &mut skipped,
    );

    // The autonomous adversarial investigation: from Standard onward, this is
    // the security pipeline. There is no fixed checklist of security stages —
    // the loop builds an attack-surface model, forms hypotheses from evidence,
    // and decides what to investigate as it goes. The deterministic scanners
    // above feed it observations; the fixed Secret/StaticSecurity/Auth/
    // AiSecurity/RedTeam stages no longer exist as a predetermined sequence.
    push_or_skip(
        standard_or_full,
        StageKind::Investigation,
        true,
        &mut stages,
        &mut skipped,
    );

    // Verification runs in Full whenever there is a security pipeline to verify.
    push_or_skip(
        full,
        StageKind::Verification,
        true,
        &mut stages,
        &mut skipped,
    );

    // Final review always closes the scan.
    stages.push(stage(StageKind::Review, true));

    StagePlan {
        stages,
        skipped,
        security_modules: profile
            .security_modules()
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};

    fn profile(frontend: bool, backend: bool, auth: bool, ai: bool, infra: bool) -> ProjectProfile {
        ProjectProfile {
            project_type: ProjectType::WebApp,
            frameworks: vec![],
            languages: vec!["TypeScript".into()],
            package_managers: vec!["npm".into()],
            has_backend: backend,
            has_frontend: frontend,
            has_database: false,
            has_api: backend,
            has_authentication: auth,
            has_ai: ai,
            has_containers: infra,
            has_infrastructure: infra,
            has_mobile: false,
            is_git_repo: true,
            is_empty: false,
            manifests: vec!["package.json".into()],
            evidence: vec![],
            discovery: Default::default(),
        }
    }

    #[test]
    fn quick_is_small_and_no_security_pipeline() {
        let plan = build_plan(&profile(true, true, true, true, true), ScanMode::Quick);
        // Discovery, Build&Test, Review — a lean set.
        assert!(
            plan.agent_count() >= 2 && plan.agent_count() <= 3,
            "quick used {} agents",
            plan.agent_count()
        );
        assert!(!plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Investigation));
        assert!(!plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Verification));
        // It records what a fuller mode would have run.
        assert!(plan.skipped.iter().any(|s| s == "Autonomous Investigation"));
    }

    #[test]
    fn standard_is_mid_sized() {
        let plan = build_plan(&profile(true, true, true, true, true), ScanMode::Standard);
        let count = plan.agent_count();
        assert!((3..=7).contains(&count), "standard used {count} agents");
        assert!(plan.stages.iter().any(|s| s.kind == StageKind::Runtime));
        assert!(plan.stages.iter().any(|s| s.kind == StageKind::FrontendQa));
        assert!(plan.stages.iter().any(|s| s.kind == StageKind::Dependency));
        // The autonomous investigation runs from Standard onward.
        assert!(plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Investigation));
        // Full-only verification is still absent.
        assert!(!plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Verification));
    }

    #[test]
    fn the_investigation_runs_on_any_agent_scan_mode() {
        for mode in [ScanMode::Standard, ScanMode::Full] {
            let plan = build_plan(&profile(true, true, false, false, false), mode);
            assert!(
                plan.stages
                    .iter()
                    .any(|s| s.kind == StageKind::Investigation),
                "no investigation in {mode:?}"
            );
        }
        // Quick stays lean: no security pipeline at all.
        let quick = build_plan(&profile(true, true, true, true, true), ScanMode::Quick);
        assert!(!quick
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Investigation));
        assert!(quick
            .skipped
            .iter()
            .any(|s| s == "Autonomous Investigation"));
    }

    #[test]
    fn full_activates_everything_the_profile_supports() {
        let plan = build_plan(&profile(true, true, true, true, true), ScanMode::Full);
        // One autonomous investigation stage replaces the fixed security
        // checklist — this is the architecture ProofCheck moved to.
        assert!(plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Investigation));
        // No fixed checklist stages remain in the plan.
        assert!(!plan.stages.iter().any(|s| matches!(
            s.id.as_str(),
            "secret" | "static-security" | "auth" | "red-team"
        )));
        assert!(plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Verification));
        assert!(plan
            .security_modules
            .iter()
            .any(|m| m == "owasp-llm-top-10"));
    }

    #[test]
    fn full_still_runs_verification_when_there_is_a_security_pipeline() {
        let plan = build_plan(&profile(true, true, false, false, false), ScanMode::Full);
        assert!(plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Investigation));
        assert!(plan
            .stages
            .iter()
            .any(|s| s.kind == StageKind::Verification));
        // The investigation stage is never profile-gated: the engine decides
        // what to investigate from what it discovers.
        assert!(!plan.stages.iter().any(|s| s.id == "auth"));
    }

    #[test]
    fn frontend_qa_needs_a_frontend() {
        let plan = build_plan(
            &profile(false, true, false, false, false),
            ScanMode::Standard,
        );
        assert!(!plan.stages.iter().any(|s| s.kind == StageKind::FrontendQa));
        assert!(plan.stages.iter().any(|s| s.kind == StageKind::Backend));
    }

    #[test]
    fn full_stays_within_swarm_ceiling() {
        let plan = build_plan(&profile(true, true, true, true, true), ScanMode::Full);
        // Spec: typical 6-12; hard ceiling is the session cap of 16.
        assert!(plan.stages.len() <= 16);
    }
}
