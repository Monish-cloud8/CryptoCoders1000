//! The Coordinator: it drives one scan through its planned stages, in order,
//! and combines what they find. It owns sequencing and nothing side-effecting —
//! every process launch, agent run, git call and save goes through a
//! [`ScanHost`], so the whole flow is testable with a fake host that returns
//! canned output. `lib.rs` supplies the real host built on the session manager
//! and the git module.
//!
//! The Coordinator invents nothing. Deterministic stages (build, tests,
//! dependency and infrastructure scanners) produce findings from real command
//! and scanner output. Agent stages produce findings only from an agent's
//! evidence-bearing JSON. The verification pass independently reviews the
//! serious agent findings before they score. The final review is written from
//! the numbers the scan already computed.

use std::collections::BTreeSet;

use super::agents;
use super::detectors;
use super::plan::{StageKind, StagePlan};
use super::scan::{
    self, Category, CommandCheck, CommandCheckStatus, EvaluatedStages, Evidence, Finding,
    FindingStatus, ScanCompletionStatus, ScanMode, ScanRecord, ScanStatus, Severity,
    SeveritySource, StageState, Verification,
};
use super::scanners::{self};

/// A command's result. `ran` is false when the command could not start at all
/// (binary missing) — distinct from a non-zero exit, which is a real failure.
#[derive(Debug, Clone)]
pub struct CommandOutcome {
    pub ran: bool,
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub missing_executable: bool,
    pub blocked: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
}

impl CommandOutcome {
    pub fn ok(&self) -> bool {
        self.ran
            && self.code == Some(0)
            && !self.timed_out
            && !self.cancelled
            && self.signal.is_none()
    }
    /// A tail of the combined output, for evidence.
    pub fn tail(&self, max: usize) -> String {
        let combined = format!("{}\n{}", self.stdout.trim_end(), self.stderr.trim_end());
        let combined = combined.trim();
        let chars: Vec<char> = combined.chars().collect();
        if chars.len() <= max {
            combined.to_string()
        } else {
            chars[chars.len() - max..].iter().collect()
        }
    }

    fn status(&self, missing_script: bool) -> CommandCheckStatus {
        if self.blocked {
            CommandCheckStatus::Blocked
        } else if self.cancelled {
            CommandCheckStatus::Cancelled
        } else if self.timed_out {
            CommandCheckStatus::TimedOut
        } else if self.missing_executable {
            CommandCheckStatus::ToolUnavailable
        } else if !self.ran {
            CommandCheckStatus::NotRun
        } else if missing_script {
            CommandCheckStatus::NotApplicable
        } else if self.ok() {
            CommandCheckStatus::Passed
        } else if self.code.is_some() {
            CommandCheckStatus::Failed
        } else {
            CommandCheckStatus::CommandFailed
        }
    }
}

/// The side effects the Coordinator needs. The host is bound to one project
/// directory. Every method must be non-destructive to the user's source.
///
/// The tool methods (read/search/list/request) back the autonomous
/// investigation's tool layer; the `ToolScope` gate lives in `tools.rs` and
/// the host enforces it on every call — a refused call returns `None`/empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRunFailure {
    Unavailable,
    LaunchFailed,
    TimedOut,
    Cancelled,
    SessionLost,
    ProcessFailed,
    EmptyOutput,
    TruncatedOutput,
}

impl AgentRunFailure {
    pub fn description(self) -> &'static str {
        match self {
            Self::Unavailable => "No supported agent CLI was available",
            Self::LaunchFailed => "The agent CLI could not be launched",
            Self::TimedOut => "The agent CLI timed out",
            Self::Cancelled => "The agent run was cancelled",
            Self::SessionLost => "The agent session ended unexpectedly",
            Self::ProcessFailed => "The agent CLI exited unsuccessfully",
            Self::EmptyOutput => "The agent CLI returned no answer",
            Self::TruncatedOutput => "The agent response exceeded the captured-output limit",
        }
    }
}

pub trait ScanHost {
    fn now(&self) -> u64;
    fn cancelled(&self) -> bool;
    /// Persist the in-progress scan and emit it to the UI.
    fn emit(&self, scan: &ScanRecord);
    /// `git status --porcelain` output, or `None` when not a git repo.
    fn git_status(&self) -> Option<String>;
    /// Run a build/test command in the project directory.
    fn run_command(&self, program: &str, args: &[String], timeout_ms: u64) -> CommandOutcome;
    /// Whether a security tool's binary is installed.
    fn scanner_available(&self, name: &str) -> bool;
    /// Run a scanner and preserve its exact process outcome. Scanner exit code
    /// 1 may legitimately mean "findings found", so callers validate both the
    /// process state and the scanner's machine-readable output schema.
    fn run_scanner(&self, program: &str, args: &[String], timeout_ms: u64) -> CommandOutcome;
    /// Run a read-only agent with a scoped prompt and preserve typed failures.
    fn run_agent(&self, prompt: &str, timeout_ms: u64) -> Result<String, AgentRunFailure>;
    /// A short, absolute-path-free file inventory line for scoped agent context
    /// (e.g. "src/db.ts, src/auth.ts, ..."). Bounded by the caller.
    fn context_for(&self, kind: StageKind) -> String;
    /// Count of source files discovered, for coverage denominators.
    fn source_file_count(&self) -> u32;

    /* --- the autonomous investigation tool layer --- */

    /// The canonical project directory — the boundary of every tool call.
    fn project_dir(&self) -> &std::path::Path;
    /// The authorized local runtime target, if one exists. `None` means no
    /// runtime testing is permitted and the loop relies on static evidence.
    fn authorized_target(&self) -> Option<super::tools::AuthorizedTarget>;
    /// A bounded, project-relative list of source files.
    fn source_files(&self, max: usize) -> Vec<String>;
    /// A bounded, project-relative list of generated text artifacts. This is
    /// separate from source inventory so build output cannot crowd out code
    /// review, while injected client secrets still get checked.
    fn artifact_files(&self, _max: usize) -> Vec<String> {
        Vec::new()
    }
    /// Scoped read of one project file (relative path). `None` when refused
    /// or unreadable.
    fn read_file(&self, path: &str) -> Option<String>;
    /// Scoped code search over the project; returns matching `file:line` hits.
    fn search_code(&self, pattern: &str) -> Vec<String>;
    /// Scoped non-destructive probe of the authorized local target. `None`
    /// when no target exists or the request was refused.
    fn send_authorized_local_request(&self, method: &str, path: &str) -> Option<String>;
    /// Structured runtime response. Implementations that only support the
    /// legacy body probe do not produce a status assertion, so they cannot
    /// confirm a vulnerability by themselves.
    fn send_authorized_local_response(
        &self,
        method: &str,
        path: &str,
    ) -> Option<super::tools::RuntimeResponse> {
        self.send_authorized_local_request(method, path)
            .map(|body| super::tools::RuntimeResponse {
                method: method.to_string(),
                path: path.to_string(),
                status: 0,
                headers: Vec::new(),
                body,
                elapsed_ms: 0,
            })
    }
    /// Returns the current KEV snapshot or an explicit unavailable error.
    fn kev_cves(&self) -> Result<BTreeSet<String>, String> {
        Err("KEV enrichment unavailable".to_string())
    }
    /// Stops the locally launched target after the loop is done.
    fn stop_local_target(&self);
}

const BUILD_TIMEOUT_MS: u64 = 5 * 60 * 1000;
const SCANNER_TIMEOUT_MS: u64 = 4 * 60 * 1000;
const AGENT_TIMEOUT_MS: u64 = 4 * 60 * 1000;

/* --- build & test command inference --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    Build,
    Test,
    Typecheck,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCommand {
    pub label: String,
    pub kind: CommandKind,
    pub program: String,
    pub args: Vec<String>,
    /// Quick mode runs only the essentials (build, typecheck). Standard/Full
    /// add tests and lint.
    pub essential: bool,
}

/// Infers the project's official build/test commands from its package managers.
/// Deterministic and testable. Only commands whose tool the profile implies are
/// emitted; a missing script is handled at run time, not guessed here.
pub fn infer_commands(
    profile: &super::discovery::ProjectProfile,
    mode: ScanMode,
) -> Vec<PlannedCommand> {
    let mut commands = Vec::new();
    let node_pm = unambiguous_node_package_manager(profile);
    if let Some(pm) = node_pm {
        commands.push(PlannedCommand {
            label: format!("{pm} run build"),
            kind: CommandKind::Build,
            program: pm.clone(),
            args: vec!["run".into(), "build".into()],
            essential: true,
        });
        if profile.languages.iter().any(|l| l == "TypeScript") {
            commands.push(PlannedCommand {
                label: format!("{pm} run typecheck"),
                kind: CommandKind::Typecheck,
                program: pm.clone(),
                args: vec!["run".into(), "typecheck".into()],
                essential: true,
            });
        }
        commands.push(PlannedCommand {
            label: format!("{pm} test"),
            kind: CommandKind::Test,
            program: pm.clone(),
            args: vec!["test".into()],
            essential: false,
        });
    }
    if profile.package_managers.iter().any(|m| m == "cargo") {
        let cargo_manifest = unambiguous_shallowest_manifest(profile, "Cargo.toml");
        let cargo_ambiguous = cargo_manifest.is_none()
            && profile
                .manifests
                .iter()
                .filter(|manifest| manifest.ends_with("Cargo.toml"))
                .count()
                > 1
            && !profile
                .manifests
                .iter()
                .any(|manifest| manifest == "Cargo.toml");
        if !cargo_ambiguous {
            let cargo_manifest =
                cargo_manifest.filter(|manifest| manifest.as_str() != "Cargo.toml");
            let cargo_args = |subcommand: &str| {
                let mut args = vec![subcommand.to_string()];
                if let Some(manifest) = cargo_manifest.as_ref() {
                    args.extend(["--manifest-path".to_string(), manifest.clone()]);
                }
                args
            };
            commands.push(PlannedCommand {
                label: "cargo build".into(),
                kind: CommandKind::Build,
                program: "cargo".into(),
                args: cargo_args("build"),
                essential: true,
            });
            commands.push(PlannedCommand {
                label: "cargo test".into(),
                kind: CommandKind::Test,
                program: "cargo".into(),
                args: cargo_args("test"),
                essential: false,
            });
        }
    }
    if profile.package_managers.iter().any(|m| m == "go") {
        commands.push(PlannedCommand {
            label: "go build ./...".into(),
            kind: CommandKind::Build,
            program: "go".into(),
            args: vec!["build".into(), "./...".into()],
            essential: true,
        });
    }
    // Quick mode: essentials only.
    if mode == ScanMode::Quick {
        commands.retain(|c| c.essential);
    }
    commands
}

fn unambiguous_node_package_manager(profile: &super::discovery::ProjectProfile) -> Option<String> {
    let lockfile_manager = |manifest: &str| {
        let name = std::path::Path::new(manifest)
            .file_name()
            .and_then(|name| name.to_str())?;
        match name {
            "package-lock.json" => Some("npm"),
            "yarn.lock" => Some("yarn"),
            "pnpm-lock.yaml" => Some("pnpm"),
            _ => None,
        }
    };
    let candidates = profile
        .manifests
        .iter()
        .filter_map(|manifest| {
            lockfile_manager(manifest).map(|manager| {
                (
                    manifest.matches('/').count(),
                    manager.to_string(),
                    manifest.as_str(),
                )
            })
        })
        .collect::<Vec<_>>();
    if let Some(min_depth) = candidates.iter().map(|candidate| candidate.0).min() {
        let managers = candidates
            .iter()
            .filter(|candidate| candidate.0 == min_depth)
            .map(|candidate| candidate.1.clone())
            .collect::<BTreeSet<_>>();
        if managers.len() == 1 {
            return managers.into_iter().next();
        }
        return None;
    }

    // With no lockfile, only assume npm when a root package.json exists. A
    // nested package.json may be one workspace among many and is not a safe
    // instruction to run npm from the repository root.
    profile
        .manifests
        .iter()
        .any(|manifest| manifest == "package.json")
        .then(|| "npm".to_string())
}

fn command_inference_warnings(profile: &super::discovery::ProjectProfile) -> Vec<String> {
    let mut warnings = Vec::new();
    let node_lockfiles = profile
        .manifests
        .iter()
        .filter(|manifest| {
            matches!(
                std::path::Path::new(manifest)
                    .file_name()
                    .and_then(|name| name.to_str()),
                Some("package-lock.json" | "yarn.lock" | "pnpm-lock.yaml")
            )
        })
        .collect::<Vec<_>>();
    if let Some(min_depth) = node_lockfiles
        .iter()
        .map(|manifest| manifest.matches('/').count())
        .min()
    {
        let managers = node_lockfiles
            .iter()
            .filter(|manifest| manifest.matches('/').count() == min_depth)
            .filter_map(|manifest| {
                match std::path::Path::new(manifest)
                    .file_name()
                    .and_then(|name| name.to_str())
                {
                    Some("package-lock.json") => Some("npm"),
                    Some("yarn.lock") => Some("yarn"),
                    Some("pnpm-lock.yaml") => Some("pnpm"),
                    _ => None,
                }
            })
            .collect::<BTreeSet<_>>();
        if managers.len() > 1 {
            warnings.push(format!(
                "Multiple equally-rooted Node package managers were discovered ({}); ProofCheck refused to guess which build/test command owns the repository",
                managers.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
    }

    let cargo_manifests = profile
        .manifests
        .iter()
        .filter(|manifest| manifest.ends_with("Cargo.toml"))
        .collect::<Vec<_>>();
    if !cargo_manifests
        .iter()
        .any(|manifest| manifest.as_str() == "Cargo.toml")
    {
        if let Some(min_depth) = cargo_manifests
            .iter()
            .map(|manifest| manifest.matches('/').count())
            .min()
        {
            let shallowest = cargo_manifests
                .iter()
                .filter(|manifest| manifest.matches('/').count() == min_depth)
                .count();
            if shallowest > 1 {
                warnings.push(
                    "Multiple equally-rooted Cargo manifests were discovered; ProofCheck refused to choose one workspace arbitrarily"
                        .to_string(),
                );
            }
        }
    }
    warnings
}

fn unambiguous_shallowest_manifest(
    profile: &super::discovery::ProjectProfile,
    file_name: &str,
) -> Option<String> {
    let matches = profile
        .manifests
        .iter()
        .filter(|manifest| {
            std::path::Path::new(manifest)
                .file_name()
                .and_then(|name| name.to_str())
                == Some(file_name)
        })
        .collect::<Vec<_>>();
    if matches.is_empty() {
        return None;
    }
    if let Some(root) = matches
        .iter()
        .find(|manifest| manifest.as_str() == file_name)
    {
        return Some((*root).clone());
    }
    let min_depth = matches
        .iter()
        .map(|manifest| manifest.matches('/').count())
        .min()?;
    let shallowest = matches
        .into_iter()
        .filter(|manifest| manifest.matches('/').count() == min_depth)
        .collect::<Vec<_>>();
    (shallowest.len() == 1).then(|| shallowest[0].clone())
}

/// Derives which score categories a completed scan evaluated, from its stage
/// states. Categories count only when a matching check actually ran. Used to
/// re-score after a triage change without fabricating a score for untested work.
pub fn evaluated_from_stages(scan: &ScanRecord) -> EvaluatedStages {
    let done = |id: &str| {
        scan.stages
            .iter()
            .any(|stage| stage.id == id && stage.state == StageState::Complete)
    };
    let dependency_done = done("dependency");
    let investigation_done = done("investigation")
        && scan.investigation.as_ref().is_some_and(|state| {
            state.investigations.iter().any(|investigation| {
                matches!(
                    investigation.outcome,
                    super::investigation::InvestigationOutcome::Completed
                )
            })
        });
    let any_security = dependency_done || investigation_done;
    let completed_command = |kind: CommandKind| {
        let kind = command_kind_label(kind);
        scan.command_checks.iter().any(|check| {
            check.kind == kind
                && matches!(
                    check.status,
                    CommandCheckStatus::Passed | CommandCheckStatus::Failed
                )
        })
    };
    // Compatibility for records written before command_checks existed. New
    // records always use the structured execution facts above.
    let legacy_attempted = |kind: CommandKind| {
        if !scan.command_checks.is_empty() {
            return false;
        }
        infer_commands(&scan.profile, scan.mode)
            .iter()
            .any(|command| command.kind == kind && !scan.checks_skipped.contains(&command.label))
    };
    EvaluatedStages {
        build: completed_command(CommandKind::Build)
            || completed_command(CommandKind::Typecheck)
            || (done("build-test")
                && (legacy_attempted(CommandKind::Build)
                    || legacy_attempted(CommandKind::Typecheck))),
        tests: completed_command(CommandKind::Test)
            || (done("build-test") && legacy_attempted(CommandKind::Test)),
        // There is no dedicated maintainability command or analyzer in the
        // scan plan yet. Leaving this evaluated manufactured a 100/100.
        maintainability: false,
        runtime: done("runtime") && scan.routes_tested > 0,
        functionality: done("frontend") || done("backend"),
        security: any_security,
        configuration: any_security || done("infrastructure"),
    }
}

/// Scores a completed ProofCheck record while preserving scope uncertainty.
/// A partial repository discovery can never be turned into a positive launch
/// verdict just because the checks that *did* run were clean.
pub fn score_scan(scan: &ScanRecord, evaluated: &EvaluatedStages) -> scan::ScoreBreakdown {
    let mut breakdown = scan::score_with_coverage(
        &scan.findings,
        evaluated,
        scan.mode,
        coverage_percent(&scan.coverage),
    );
    if (scan.profile.discovery.is_partial()
        || scan.completion_status != ScanCompletionStatus::Complete)
        && matches!(
            breakdown.verdict,
            scan::Verdict::ReadyToLaunch | scan::Verdict::ReadyWithWarnings
        )
    {
        breakdown.verdict = scan::Verdict::Inconclusive;
    }
    breakdown
}

/// Only an explicit package-manager *script lookup* failure is not applicable.
/// A running build can print "command not found", "unknown command", or the
/// default npm test stub's "no test specified" and exit nonzero. Those are
/// genuine failed checks; treating them as absent scripts hid real failures.
fn is_missing_script(outcome: &CommandOutcome, command: &PlannedCommand) -> bool {
    if outcome.ok() || !outcome.ran || outcome.blocked || outcome.timed_out {
        return false;
    }
    if !matches!(command.program.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
        return false;
    }
    let text = format!("{}\n{}", outcome.stdout, outcome.stderr).to_ascii_lowercase();
    if text.contains("missing script:")
        || text.contains("err_pnpm_no_script")
        || text.contains("script not found:")
        || text.contains("no such script")
    {
        return true;
    }
    let Some(script) = command.args.last() else {
        return false;
    };
    // Yarn's missing-script diagnostic names the exact requested script.
    // Do not confuse a missing executable *inside* a real script with this.
    let script = script.to_ascii_lowercase();
    let missing = format!("command \"{script}\" not found.");
    text.lines().any(|line| {
        let line = line.trim();
        (line.starts_with("error ") || line.starts_with("yarn error "))
            && line.contains(&missing)
    })
}

/* --- the driver --- */

/// Runs a scan to a terminal state. Assumes `scan.stages` was seeded from the
/// plan and `scan.status` is a live state. Saves after every stage.
pub fn drive(scan: &mut ScanRecord, plan: &StagePlan, host: &dyn ScanHost) {
    let summary = project_summary(scan);
    scan.repo_dirty_before = host
        .git_status()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let git_before = host.git_status();

    scan.status = ScanStatus::Running;
    scan.push_event(host.now(), "started", "Scan started");
    if scan.profile.discovery.is_partial() {
        let message = discovery_limitation_summary(&scan.profile.discovery);
        scan.checks_skipped.push(message.clone());
        scan.push_event(host.now(), "warning", &message);
    }
    host.emit(scan);

    let mut evaluated = EvaluatedStages::default();
    let mut deps_scanned = 0u32;

    for planned in plan.stages.clone() {
        if host.cancelled() {
            cancel(scan, host);
            return;
        }
        set_stage(scan, &planned.id, StageState::Running, "Working");
        host.emit(scan);

        let before = scan.findings.len();
        match planned.kind {
            StageKind::Discovery => {
                scan.status = ScanStatus::Discovering;
                scan.files_analyzed = host.source_file_count();
                run_source_detectors(scan, host);
                run_discovery_agent(scan, host, &summary);
                scan.status = ScanStatus::Running;
            }
            StageKind::Investigation => {
                scan.status = ScanStatus::Investigating;
                let investigation_completed = super::adversary::drive(scan, host);
                let state = scan.investigation.as_ref();
                let attempted = state.map(|state| state.investigations.len()).unwrap_or(0);
                let failed = state
                    .map(|state| {
                        state
                            .investigations
                            .iter()
                            .filter(|item| {
                                item.outcome == super::investigation::InvestigationOutcome::Failed
                            })
                            .count()
                    })
                    .unwrap_or(0);
                let agent_unavailable = attempted > 0
                    && failed == attempted
                    && state.is_some_and(|state| {
                        state.investigations.iter().all(|item| {
                            item.failure.as_deref()
                                == Some(AgentRunFailure::Unavailable.description())
                        })
                    });
                let no_hypotheses = state.is_some_and(|state| {
                    attempted == 0
                        && state.hypotheses.is_empty()
                        && state.stop_reason
                            == Some(super::investigation::StopReason::NoNewHypotheses)
                });
                let stage_completed = no_hypotheses || (investigation_completed && failed == 0);
                evaluated.security |= stage_completed;
                evaluated.configuration |= stage_completed;
                if no_hypotheses {
                    set_stage(
                        scan,
                        &planned.id,
                        StageState::Complete,
                        "No actionable hypotheses were found",
                    );
                } else if agent_unavailable {
                    set_stage(
                        scan,
                        &planned.id,
                        StageState::Skipped,
                        "Investigation agent unavailable; hypotheses remain unverified",
                    );
                    scan.checks_skipped.push(
                        "Autonomous investigation: no supported agent CLI was available".into(),
                    );
                } else if failed > 0 {
                    let reason = state
                        .and_then(|state| {
                            state
                                .investigations
                                .iter()
                                .find(|item| {
                                    item.outcome
                                        == super::investigation::InvestigationOutcome::Failed
                                })
                                .and_then(|item| item.failure.as_deref())
                        })
                        .unwrap_or("an investigation agent did not complete");
                    set_stage(
                        scan,
                        &planned.id,
                        StageState::Failed,
                        &format!("{failed}/{attempted} investigation(s) failed: {reason}"),
                    );
                } else if !stage_completed {
                    set_stage(
                        scan,
                        &planned.id,
                        StageState::Failed,
                        "No investigation produced a completed result",
                    );
                } else {
                    set_stage(
                        scan,
                        &planned.id,
                        StageState::Complete,
                        &format!("{attempted} investigation(s) completed"),
                    );
                }
                scan.status = ScanStatus::Running;
            }
            StageKind::BuildTest => {
                run_build_test(scan, host, &mut evaluated);
            }
            StageKind::Dependency => {
                let (scanned, completed) = run_dependency(scan, host);
                deps_scanned = scanned;
                evaluated.security |= completed;
                if !completed {
                    // Missing optional scanners limit the scope of a finished
                    // check; they are not a crashed/failed scan stage.
                    let unavailable_only = scan.command_checks.iter().any(|check| {
                        check.kind == "scanner"
                            && check.status == CommandCheckStatus::ToolUnavailable
                    }) && scan.command_checks.iter().filter(|check| check.kind == "scanner")
                        .all(|check| check.status == CommandCheckStatus::ToolUnavailable);
                    set_stage(
                        scan,
                        &planned.id,
                        if unavailable_only { StageState::Skipped } else { StageState::Failed },
                        if unavailable_only {
                            "Dependency scanners unavailable; coverage limited"
                        } else {
                            "Dependency scanner did not complete successfully"
                        },
                    );
                }
            }
            StageKind::Runtime => {
                if host.authorized_target().is_none() {
                    scan.checks_skipped
                        .push("Runtime testing: no local target was authorized".to_string());
                    set_stage(
                        scan,
                        &planned.id,
                        StageState::Skipped,
                        "No local runtime target was authorized",
                    );
                } else {
                    evaluated.runtime = run_agent_stage(scan, host, planned.kind, &summary);
                }
            }
            StageKind::FrontendQa | StageKind::Backend => {
                evaluated.functionality |= run_agent_stage(scan, host, planned.kind, &summary);
            }
            StageKind::Verification => {
                scan.status = ScanStatus::Verifying;
                run_verification(scan, host, &summary);
                scan.status = ScanStatus::Running;
            }
            StageKind::Review => {
                scan.status = ScanStatus::Reviewing;
                // Finish the review stage before calculating completion and
                // scores, so the report describes the final stage states.
            }
        }
        let removed_generated = filter_generated_artifact_findings(scan);
        if removed_generated > 0 {
            scan.push_event(
                host.now(),
                "warning",
                &format!(
                    "Ignored {removed_generated} generated-output finding(s); only the separate credential-leak pass reports built artifacts"
                ),
            );
        }
        let produced = scan.findings.len().saturating_sub(before) as u32;
        if let Some(stage) = scan.stage_mut(&planned.id) {
            stage.findings = produced;
            if host.cancelled() {
                stage.state = StageState::Skipped;
                stage.activity = "Cancelled".to_string();
            } else if !matches!(stage.state, StageState::Failed | StageState::Skipped) {
                stage.state = StageState::Complete;
                if stage.activity == "Working" {
                    stage.activity = "Complete".to_string();
                }
            }
        }
        host.emit(scan);
    }

    if host.cancelled() {
        cancel(scan, host);
        return;
    }

    // Repository safety: prove the scan did not modify source.
    let git_after = host.git_status();
    scan.repo_modified = match (&git_before, &git_after) {
        (Some(before), Some(after)) => before != after,
        _ => false,
    };
    if scan.repo_modified {
        scan.push_event(
            host.now(),
            "warning",
            "Git status changed during the scan. Enabled project commands or concurrent edits may have changed files.",
        );
    }

    scan.status = ScanStatus::Complete;
    scan.finished_at = Some(host.now());
    // Only categories backed by executed checks contribute to the score.
    // Maintainability has no implemented stage and must remain unevaluated.
    finalize(scan, plan, host, &evaluated, deps_scanned);
    scan.push_event(host.now(), "finished", "Scan complete");
    host.emit(scan);
}

fn discovery_limitation_summary(discovery: &super::discovery::DiscoveryReport) -> String {
    let mut reasons = Vec::new();
    if discovery.hit_entry_limit {
        reasons.push("entry limit reached".to_string());
    }
    if !discovery.errors.is_empty() {
        reasons.push(format!("{} read error(s)", discovery.errors.len()));
    }
    if !discovery.skipped_paths.is_empty() {
        reasons.push(format!("{} path(s) skipped", discovery.skipped_paths.len()));
    }
    if !discovery.malformed_manifests.is_empty() {
        reasons.push(format!(
            "{} malformed manifest(s)",
            discovery.malformed_manifests.len()
        ));
    }
    format!(
        "Repository discovery was partial ({}); positive launch readiness is disabled for this scan",
        reasons.join(", ")
    )
}

fn cancel(scan: &mut ScanRecord, host: &dyn ScanHost) {
    scan.status = ScanStatus::Cancelled;
    scan.completion_status = ScanCompletionStatus::Partial;
    scan.finished_at = Some(host.now());
    for stage in scan.stages.iter_mut() {
        if matches!(stage.state, StageState::Running | StageState::Waiting) {
            stage.state = StageState::Skipped;
            stage.activity = "Cancelled".to_string();
        }
    }
    // Findings gathered before the stop are kept and numbered so the UI can
    // show them, but no score or verdict is invented for an incomplete scan.
    filter_generated_artifact_findings(scan);
    scan.findings = scan::finalize(std::mem::take(&mut scan.findings));
    scan.push_event(host.now(), "finished", "Scan cancelled");
    host.emit(scan);
}

/// Agent stages can inspect a project directory directly, so their own scope
/// is broader than the authored-source inventory. Generated output is allowed
/// through only when it came from the explicit redacted artifact credential
/// pass; source/data-flow claims from bundles are not project vulnerabilities.
fn filter_generated_artifact_findings(scan: &mut ScanRecord) -> usize {
    let before = scan.findings.len();
    scan.findings.retain(|finding| {
        let Some(file) = finding.file.as_deref() else {
            return true;
        };
        if !detectors::is_generated_artifact_path(file) {
            return true;
        }
        finding.category == Category::Secret
            || finding.scanner_source.is_some()
            || finding.evidence.iter().any(|evidence| {
                matches!(
                    evidence.kind.trim().to_ascii_lowercase().as_str(),
                    "scanner" | "dependency"
                )
            })
    });
    before.saturating_sub(scan.findings.len())
}

fn set_stage(scan: &mut ScanRecord, id: &str, state: StageState, activity: &str) {
    if let Some(stage) = scan.stage_mut(id) {
        stage.state = state;
        stage.activity = activity.to_string();
    }
}

fn project_summary(scan: &ScanRecord) -> String {
    let p = &scan.profile;
    format!(
        "{:?}; frameworks: {}; languages: {}",
        p.project_type,
        if p.frameworks.is_empty() {
            "none detected".to_string()
        } else {
            p.frameworks.join(", ")
        },
        if p.languages.is_empty() {
            "none detected".to_string()
        } else {
            p.languages.join(", ")
        },
    )
}

fn run_discovery_agent(scan: &mut ScanRecord, host: &dyn ScanHost, _summary: &str) {
    scan.push_event(
        host.now(),
        "discovery",
        &format!(
            "{:?} project — {} manifest(s), {} source file(s)",
            scan.profile.project_type,
            scan.profile.manifests.len(),
            scan.files_analyzed
        ),
    );
}

fn run_build_test(scan: &mut ScanRecord, host: &dyn ScanHost, evaluated: &mut EvaluatedStages) {
    for warning in command_inference_warnings(&scan.profile) {
        scan.checks_skipped.push(warning.clone());
        scan.push_event(host.now(), "build", &warning);
    }
    let commands = infer_commands(&scan.profile, scan.mode);
    if commands.is_empty() {
        let reason =
            "No unambiguous supported build/test command could be selected; command verification remains untested.";
        if !scan.checks_skipped.iter().any(|check| check == reason) {
            scan.checks_skipped.push(reason.to_string());
        }
        scan.push_event(host.now(), "build", reason);
        set_stage(
            scan,
            "build-test",
            StageState::Skipped,
            "No supported build/test command selected",
        );
        return;
    }
    let checks_before = scan.command_checks.len();
    for command in commands {
        if host.cancelled() {
            return;
        }
        let outcome = host.run_command(&command.program, &command.args, BUILD_TIMEOUT_MS);
        let missing_script = is_missing_script(&outcome, &command);
        let command_status = outcome.status(missing_script);
        scan.command_checks.push(CommandCheck {
            label: command.label.clone(),
            kind: command_kind_label(command.kind).to_string(),
            program: command.program.clone(),
            args: command.args.clone(),
            status: command_status,
            exit_code: outcome.code,
            signal: outcome.signal,
            duration_ms: outcome.duration_ms,
            stdout_tail: crate::credentials::redact(&bounded_tail(&outcome.stdout, 1_400)),
            stderr_tail: crate::credentials::redact(&bounded_tail(&outcome.stderr, 1_400)),
        });

        if command_status != CommandCheckStatus::Passed
            && command_status != CommandCheckStatus::Failed
        {
            scan.checks_skipped.push(command.label.clone());
            let reason = match command_status {
                CommandCheckStatus::Blocked => "blocked by scan policy",
                CommandCheckStatus::ToolUnavailable => "tool unavailable",
                CommandCheckStatus::TimedOut => "timed out",
                CommandCheckStatus::Cancelled => "cancelled",
                CommandCheckStatus::NotApplicable => "not applicable (script not declared)",
                CommandCheckStatus::CommandFailed => "terminated without a trustworthy exit code",
                CommandCheckStatus::InvalidOutput => "returned invalid structured output",
                CommandCheckStatus::NotRun => "could not start",
                CommandCheckStatus::Passed | CommandCheckStatus::Failed => unreachable!(),
            };
            scan.push_event(
                host.now(),
                "build",
                &format!("{} untested: {reason}", command.label),
            );
            continue;
        }
        // A real zero or non-zero exit both mean the category was evaluated.
        // Pass/fail affects findings, not whether the command happened.
        match command.kind {
            CommandKind::Build | CommandKind::Typecheck => evaluated.build = true,
            CommandKind::Test => evaluated.tests = true,
        }
        if command_status == CommandCheckStatus::Passed {
            scan.push_event(host.now(), "build", &format!("{} passed", command.label));
        } else {
            let (category, severity) = match command.kind {
                CommandKind::Build => (Category::Build, Severity::Critical),
                CommandKind::Typecheck => (Category::Build, Severity::High),
                CommandKind::Test => (Category::Tests, Severity::High),
            };
            scan.findings.push(Finding {
                id: String::new(),
                code: format!("cmd-fail:{}", command.label.replace(' ', "-")),
                category,
                title: format!("{} failed", command.label),
                description: format!(
                    "The command `{}` exited with {}. A failing build or test suite blocks a launch.",
                    command.label,
                    outcome.code.map(|c| c.to_string()).unwrap_or_else(|| "an error".into()),
                ),
                severity,
                severity_source: SeveritySource::External,
                confidence: 100,
                status: FindingStatus::Confirmed,
                triage: Default::default(),
                file: None,
                start_line: None,
                end_line: None,
                cwe_id: None,
                owasp_category: None,
                cve_ids: vec![],
                known_exploited: false,
                scanner_source: None,
                affected_component: Some(command.label.clone()),
                fixed_version: None,
                dependency_scope: None,
                advisory_source: None,
                recommendation: "Fix the failure shown in the command output before launching.".to_string(),
                detected_by: "Build & Test Agent".to_string(),
                verification: None,
                evidence: vec![Evidence {
                    kind: if command.kind == CommandKind::Test { "test".into() } else { "build".into() },
                    source: command.label.clone(),
                    detail: crate::credentials::redact(&outcome.tail(1_400)),
                    at: host.now(),
                }],
                created_at: host.now(),
            });
            scan.push_event(host.now(), "build", &format!("{} failed", command.label));
        }
    }
    let stage_checks = &scan.command_checks[checks_before..];
    if !stage_checks.iter().any(|check| {
        matches!(
            check.status,
            CommandCheckStatus::Passed | CommandCheckStatus::Failed
        )
    }) {
        let all_blocked = !stage_checks.is_empty()
            && stage_checks
                .iter()
                .all(|check| check.status == CommandCheckStatus::Blocked);
        let activity = if all_blocked {
            "Build/test commands were not authorized"
        } else {
            "No build/test command completed"
        };
        set_stage(scan, "build-test", StageState::Skipped, activity);
    }
}

fn command_kind_label(kind: CommandKind) -> &'static str {
    match kind {
        CommandKind::Build => "build",
        CommandKind::Test => "test",
        CommandKind::Typecheck => "typecheck",
    }
}

fn bounded_tail(text: &str, max_chars: usize) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    if chars.len() <= max_chars {
        text.to_string()
    } else {
        chars[chars.len() - max_chars..].iter().collect()
    }
}

fn run_source_detectors(scan: &mut ScanRecord, host: &dyn ScanHost) {
    let files = host.source_files(800);
    let artifacts = host.artifact_files(400);
    // `source_files(800)` is intentionally bounded for responsiveness. Keep
    // the broader discovery denominator so a large project cannot look fully
    // inspected merely because the detector's input was capped.
    let discovered = scan.files_analyzed.max(files.len() as u32);
    if discovered > 5_000 {
        let warning = "The source inventory exceeded the 5,000-file reporting limit; actual source count may be higher and the static analyzer only inspects a bounded sample.";
        scan.checks_skipped.push(warning.to_string());
        scan.push_event(host.now(), "warning", warning);
    }
    let source_report = detectors::scan(&files, &|path| host.read_file(path), host.now());
    scan.analysis_symbols = source_report.symbols;
    scan.analysis_edges = source_report.edges;
    let mut artifact_report =
        detectors::scan_artifacts(&artifacts, &|path| host.read_file(path), host.now());
    for finding in &mut artifact_report.findings {
        finding.detected_by = "Deterministic generated-artifact secret detector".to_string();
    }
    let findings = source_report.findings.len() + artifact_report.findings.len();
    scan.findings.extend(source_report.findings);
    scan.findings.extend(artifact_report.findings);
    if discovered > 0 {
        scan.coverage.push(scan::CoverageRow {
            label: "Static source checks".into(),
            discovered,
            inspected: source_report.files_scanned,
        });
        let analysis_discovered = source_report
            .analysis_files_scanned
            .saturating_add(source_report.analysis_files_skipped);
        if analysis_discovered > 0 {
            scan.coverage.push(scan::CoverageRow {
                label: "Bounded symbols and cross-file taint".into(),
                discovered: analysis_discovered,
                inspected: source_report.analysis_files_scanned,
            });
        }
    }
    if !artifacts.is_empty() {
        scan.coverage.push(scan::CoverageRow {
            label: "Built artifacts (bounded sample)".into(),
            discovered: artifacts.len() as u32,
            inspected: artifact_report.files_scanned,
        });
    }
    scan.push_event(
        host.now(),
        "discovery",
        &format!(
            "Static source checks inspected {}/{} source file(s) and {}/{} built artifact(s); found {} high-signal pattern(s)",
            source_report.files_scanned,
            discovered,
            artifact_report.files_scanned,
            artifacts.len(),
            findings
        ),
    );
    let skipped = source_report.files_skipped + artifact_report.files_skipped;
    if skipped > 0 {
        scan.push_event(
            host.now(),
            "warning",
            &format!(
                "Static source checks could not read {} file(s); coverage is reduced",
                skipped
            ),
        );
    }
}

fn run_dependency(scan: &mut ScanRecord, host: &dyn ScanHost) -> (u32, bool) {
    let mut any = false;
    let mut inspected_manifests = BTreeSet::new();
    let manifest_set = scan
        .profile
        .manifests
        .iter()
        .map(|manifest| normalize_scanner_path(manifest, host.project_dir()))
        .collect::<BTreeSet<_>>();
    for adapter in scanners::adapters() {
        if !adapter.supported(&scan.profile) {
            continue;
        }
        let dir = std::path::Path::new(".");
        let (program, args) = adapter.command(dir);
        if !host.scanner_available(adapter.name()) {
            scan.coverage.push(scan::CoverageRow {
                label: format!("Dependency scanner: {}", adapter.name()),
                discovered: 1,
                inspected: 0,
            });
            if !scan.tools_unavailable.iter().any(|t| t == adapter.name()) {
                scan.tools_unavailable.push(adapter.name().to_string());
            }
            scan.command_checks.push(CommandCheck {
                label: adapter.name().to_string(),
                kind: "scanner".to_string(),
                program: program.clone(),
                args: args.clone(),
                status: CommandCheckStatus::ToolUnavailable,
                exit_code: None,
                signal: None,
                duration_ms: 0,
                stdout_tail: String::new(),
                stderr_tail: String::new(),
            });
            scan.push_event(
                host.now(),
                "dependency",
                &format!("{} is not installed; skipped", adapter.name()),
            );
            continue;
        }
        scan.push_event(
            host.now(),
            "dependency",
            &format!("Running {}", adapter.name()),
        );
        let outcome = host.run_scanner(&program, &args, SCANNER_TIMEOUT_MS);
        let execution_status = scanner_execution_status(&outcome);
        if execution_status != CommandCheckStatus::Passed {
            scan.coverage.push(scan::CoverageRow {
                label: format!("Dependency scanner: {}", adapter.name()),
                discovered: 1,
                inspected: 0,
            });
            scan.command_checks.push(CommandCheck {
                label: adapter.name().to_string(),
                kind: "scanner".to_string(),
                program: program.clone(),
                args: args.clone(),
                status: execution_status,
                exit_code: outcome.code,
                signal: outcome.signal,
                duration_ms: outcome.duration_ms,
                stdout_tail: crate::credentials::redact(&bounded_tail(&outcome.stdout, 1_400)),
                stderr_tail: crate::credentials::redact(&bounded_tail(&outcome.stderr, 1_400)),
            });
            let reason = scanner_status_reason(execution_status);
            scan.checks_skipped
                .push(format!("{}: {reason}", adapter.name()));
            scan.push_event(
                host.now(),
                "dependency",
                &format!("{} did not complete: {reason}", adapter.name()),
            );
            continue;
        }
        if !adapter.valid_output(&outcome.stdout) {
            scan.coverage.push(scan::CoverageRow {
                label: format!("Dependency scanner: {}", adapter.name()),
                discovered: 1,
                inspected: 0,
            });
            scan.command_checks.push(CommandCheck {
                label: adapter.name().to_string(),
                kind: "scanner".to_string(),
                program: program.clone(),
                args: args.clone(),
                status: CommandCheckStatus::InvalidOutput,
                exit_code: outcome.code,
                signal: outcome.signal,
                duration_ms: outcome.duration_ms,
                stdout_tail: crate::credentials::redact(&bounded_tail(&outcome.stdout, 1_400)),
                stderr_tail: crate::credentials::redact(&bounded_tail(&outcome.stderr, 1_400)),
            });
            scan.checks_skipped
                .push(format!("{}: invalid or incomplete report", adapter.name()));
            scan.push_event(
                host.now(),
                "dependency",
                &format!(
                    "{} returned an unreadable report; dependency coverage remains untested",
                    adapter.name()
                ),
            );
            continue;
        }
        scan.command_checks.push(CommandCheck {
            label: adapter.name().to_string(),
            kind: "scanner".to_string(),
            program: program.clone(),
            args: args.clone(),
            status: CommandCheckStatus::Passed,
            exit_code: outcome.code,
            signal: outcome.signal,
            duration_ms: outcome.duration_ms,
            stdout_tail: crate::credentials::redact(&bounded_tail(&outcome.stdout, 1_400)),
            stderr_tail: crate::credentials::redact(&bounded_tail(&outcome.stderr, 1_400)),
        });
        let found = adapter.parse(&outcome.stdout, host.now());
        scan.coverage.push(scan::CoverageRow {
            label: format!("Dependency scanner: {}", adapter.name()),
            discovered: 1,
            inspected: 1,
        });
        any = true;
        let reported_inputs = adapter.inspected_inputs(&outcome.stdout);
        for input in &reported_inputs {
            let normalized = normalize_scanner_path(input, host.project_dir());
            if manifest_set.contains(&normalized) {
                inspected_manifests.insert(normalized);
            }
        }
        scan.push_event(
            host.now(),
            "dependency",
            &format!(
                "{} reported {} finding(s) and proved {} manifest input(s)",
                adapter.name(),
                found.len(),
                reported_inputs
                    .iter()
                    .map(|input| normalize_scanner_path(input, host.project_dir()))
                    .filter(|input| manifest_set.contains(input))
                    .collect::<BTreeSet<_>>()
                    .len()
            ),
        );
        for finding in found {
            scan.findings.push(finding);
        }
    }
    let inspected = inspected_manifests.len() as u32;
    if any && !scan.profile.manifests.is_empty() && inspected == 0 {
        scan.checks_skipped.push(
            "Dependency scanner ran but did not prove which discovered manifests it inspected"
                .to_string(),
        );
        scan.push_event(
            host.now(),
            "dependency",
            "A dependency scanner returned valid JSON but no discovered manifest could be tied to its reported inputs; dependency coverage remains incomplete",
        );
    }
    let completed = any && (scan.profile.manifests.is_empty() || inspected > 0);
    (inspected, completed)
}

fn scanner_execution_status(outcome: &CommandOutcome) -> CommandCheckStatus {
    if outcome.blocked {
        CommandCheckStatus::Blocked
    } else if outcome.cancelled {
        CommandCheckStatus::Cancelled
    } else if outcome.timed_out {
        CommandCheckStatus::TimedOut
    } else if outcome.missing_executable {
        CommandCheckStatus::ToolUnavailable
    } else if !outcome.ran {
        CommandCheckStatus::NotRun
    } else if outcome.signal.is_some() {
        CommandCheckStatus::CommandFailed
    } else if matches!(outcome.code, Some(0 | 1)) {
        // OSV/Trivy-style scanners commonly use 1 to mean findings were found.
        CommandCheckStatus::Passed
    } else {
        CommandCheckStatus::Failed
    }
}

fn scanner_status_reason(status: CommandCheckStatus) -> &'static str {
    match status {
        CommandCheckStatus::Blocked => "blocked by scan policy",
        CommandCheckStatus::Cancelled => "cancelled",
        CommandCheckStatus::TimedOut => "timed out",
        CommandCheckStatus::ToolUnavailable => "tool unavailable",
        CommandCheckStatus::NotRun => "could not start",
        CommandCheckStatus::CommandFailed => "terminated abnormally",
        CommandCheckStatus::Failed => "scanner returned an error exit code",
        CommandCheckStatus::InvalidOutput => "invalid or incomplete machine-readable output",
        CommandCheckStatus::NotApplicable => "not applicable",
        CommandCheckStatus::Passed => "completed",
    }
}

fn normalize_scanner_path(path: &str, root: &std::path::Path) -> String {
    let candidate = std::path::Path::new(path.trim());
    let relative = if candidate.is_absolute() {
        candidate.strip_prefix(root).unwrap_or(candidate)
    } else {
        candidate
    };
    relative
        .to_string_lossy()
        .trim_start_matches("./")
        .replace('\\', "/")
}

fn run_agent_stage(
    scan: &mut ScanRecord,
    host: &dyn ScanHost,
    kind: StageKind,
    summary: &str,
) -> bool {
    let Some(role) = agents::role_for(kind) else {
        return false;
    };
    let context = host.context_for(kind);
    let prompt = agents::build_prompt(kind, &role, summary, &context);
    let answer = host.run_agent(&prompt, AGENT_TIMEOUT_MS);
    let mut failure = answer
        .as_ref()
        .err()
        .copied()
        .unwrap_or(AgentRunFailure::EmptyOutput);
    let mut response_received = answer
        .as_ref()
        .map(|response| !response.trim().is_empty())
        .unwrap_or(false);
    let mut parsed = answer
        .as_ref()
        .ok()
        .and_then(|raw| agents::parse_findings_checked(raw, &role, host.now()));
    if parsed.is_none() && answer.is_ok() && !host.cancelled() {
        scan.push_event(
            host.now(),
            "agent",
            &format!(
                "{} returned an invalid structured response; retrying once",
                role.label
            ),
        );
        let retry = host.run_agent(
            &format!("{prompt}\n\nReturn only the required JSON object; the previous response was invalid."),
            AGENT_TIMEOUT_MS,
        );
        response_received |= retry
            .as_ref()
            .map(|response| !response.trim().is_empty())
            .unwrap_or(false);
        failure = retry
            .as_ref()
            .err()
            .copied()
            .unwrap_or(AgentRunFailure::EmptyOutput);
        parsed = retry
            .as_ref()
            .ok()
            .and_then(|raw| agents::parse_findings_checked(raw, &role, host.now()));
    }
    match parsed {
        Some(found) => {
            scan.push_event(
                host.now(),
                "agent",
                &format!("{} reported {} finding(s)", role.label, found.len()),
            );
            for finding in found {
                scan.findings.push(finding);
            }
            true
        }
        None => {
            // Keep launch/output failures distinct from a response that did
            // arrive but did not satisfy the stage contract.
            let activity = if response_received {
                "Agent output did not match the required structured format after retry".to_string()
            } else {
                failure.description().to_string()
            };
            if let Some(stage) = scan.stages.iter_mut().find(|s| s.id == stage_id_for(kind)) {
                stage.state = if !response_received && failure == AgentRunFailure::Unavailable {
                    StageState::Skipped
                } else {
                    StageState::Failed
                };
                stage.activity = activity.to_string();
            }
            scan.checks_skipped.push(role.label.to_string());
            scan.push_event(
                host.now(),
                "agent",
                &format!("{} could not complete: {activity}", role.label),
            );
            false
        }
    }
}

fn stage_id_for(kind: StageKind) -> &'static str {
    match kind {
        StageKind::Runtime => "runtime",
        StageKind::FrontendQa => "frontend",
        StageKind::Backend => "backend",
        _ => "",
    }
}

/// Reviews every serious agent finding. The model can add reasoning and flag
/// ambiguity, but the deterministic evidence policy owns the final status. A
/// model cannot erase a reproducible source-to-sink path or manufacture a
/// Confirmed vulnerability from prose alone.
fn run_verification(scan: &mut ScanRecord, host: &dyn ScanHost, summary: &str) {
    // Before asking a second model anything, independently prove that every
    // agent claim points at source ProofCheck can re-read. This blocks invented
    // files, invented line numbers, and fabricated source excerpts from ever
    // becoming a `Likely` result merely because another model agreed with them.
    validate_detected_agent_findings(scan, host);

    // Snapshot the indices needing verification: agent findings that are still
    // Detected and are High/Critical (the ones that would score heavily).
    let targets: Vec<usize> = scan
        .findings
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            f.status == FindingStatus::Detected
                && matches!(f.severity, Severity::Critical | Severity::High)
        })
        .map(|(i, _)| i)
        .collect();

    for index in targets {
        if host.cancelled() {
            return;
        }
        let prompt = agents::build_verification_prompt(&scan.findings[index], summary);
        let decision = host
            .run_agent(&prompt, AGENT_TIMEOUT_MS)
            .ok()
            .and_then(|a| agents::parse_verification(&a));
        let finding = &mut scan.findings[index];
        match decision {
            Some(d) => {
                finding.evidence.push(Evidence {
                    kind: super::scan::EvidenceKind::AiReasoning.as_str().to_string(),
                    source: "Verification Agent".to_string(),
                    detail: crate::credentials::redact(
                        &d.rationale.chars().take(800).collect::<String>(),
                    ),
                    at: host.now(),
                });
                let deterministic = scan::status_from_evidence(finding);
                let status = if matches!(
                    deterministic,
                    FindingStatus::Confirmed | FindingStatus::HighConfidence
                ) {
                    deterministic
                } else if d.status == FindingStatus::Confirmed {
                    // Agreement is useful supporting reasoning, but it is not
                    // reproducible evidence. Keep the issue risk-visible.
                    FindingStatus::Likely
                } else if d.status == FindingStatus::FalsePositive {
                    FindingStatus::Unconfirmed
                } else {
                    d.status
                };
                finding.status = status;
                finding.confidence = finding.confidence.min(d.confidence);
                finding.verification = Some(Verification {
                    decided: d.status,
                    rationale: d.rationale,
                    by: "Verification Agent".to_string(),
                    at: host.now(),
                });
                scan.push_event(
                    host.now(),
                    "review",
                    &format!(
                        "Verified {}: {:?}",
                        short_title(&scan.findings[index].title),
                        scan.findings[index].status
                    ),
                );
            }
            None => {
                // Could not verify. Preserve an independently strong
                // deterministic status; otherwise make the claim explicitly
                // unconfirmed rather than treating silence as a pass.
                let deterministic = scan::status_from_evidence(finding);
                if !matches!(
                    deterministic,
                    FindingStatus::Confirmed | FindingStatus::HighConfidence
                ) {
                    finding.status = FindingStatus::Unconfirmed;
                }
                finding.verification = Some(Verification {
                    decided: finding.status,
                    rationale: "Verification could not run; left unconfirmed.".to_string(),
                    by: "Verification Agent".to_string(),
                    at: host.now(),
                });
            }
        }
    }

    // Any remaining Detected finding receives the weakest status supported by
    // its attached evidence. This keeps a weak agent claim visible without
    // allowing an unverified claim to become Confirmed.
    for finding in scan.findings.iter_mut() {
        if finding.status == FindingStatus::Detected {
            let inferred = scan::status_from_evidence(finding);
            finding.status = if inferred == FindingStatus::Unconfirmed {
                FindingStatus::Likely
            } else {
                inferred
            };
        }
    }
}

fn validate_detected_agent_findings(scan: &mut ScanRecord, host: &dyn ScanHost) {
    for finding in scan
        .findings
        .iter_mut()
        .filter(|finding| finding.status == FindingStatus::Detected)
    {
        if let Err(reason) = validate_agent_source_evidence(finding, host) {
            finding.status = FindingStatus::Unconfirmed;
            finding.confidence = finding.confidence.min(25);
            finding.verification = Some(Verification {
                decided: FindingStatus::Unconfirmed,
                rationale: reason,
                by: "ProofCheck evidence validator".to_string(),
                at: host.now(),
            });
        }
    }
}

fn validate_agent_source_evidence(finding: &Finding, host: &dyn ScanHost) -> Result<(), String> {
    let Some(file) = finding
        .file
        .as_deref()
        .map(str::trim)
        .filter(|file| !file.is_empty())
    else {
        if valid_runtime_evidence(finding) {
            return Ok(());
        }
        return Err(
            "The agent claim has neither a repository anchor nor structured runtime evidence that ProofCheck can independently verify."
                .to_string(),
        );
    };
    if std::path::Path::new(file).is_absolute() || file.split(['/', '\\']).any(|part| part == "..")
    {
        return Err("The agent supplied a file path outside the allowed repository scope.".into());
    }
    if detectors::is_generated_artifact_path(file) {
        return Err(
            "Generated build output is checked separately for credential-like leaks; source findings from it are not accepted.".into(),
        );
    }
    let Some(contents) = host.read_file(file) else {
        return Err(format!(
            "The agent referenced `{file}`, but ProofCheck could not independently read that file."
        ));
    };

    let lines = contents.lines().collect::<Vec<_>>();
    if let Some(start) = finding.start_line {
        if start == 0 || start as usize > lines.len() {
            return Err(format!(
                "The agent referenced line {start} in `{file}`, but that line does not exist."
            ));
        }
        if let Some(end) = finding.end_line {
            if end < start || end as usize > lines.len() {
                return Err(format!(
                    "The agent supplied an invalid line range {start}-{end} for `{file}`."
                ));
            }
        }
    }

    let source_evidence = finding.evidence.iter().filter(|evidence| {
        matches!(
            evidence.kind.trim().to_ascii_lowercase().as_str(),
            "source"
                | "staticcode"
                | "ast"
                | "config"
                | "dataflow"
                | "data-flow"
                | "taint"
                | "controlflow"
        )
    });
    let content_normalized = normalize_source_evidence(&contents);
    let mut matched = false;
    for evidence in source_evidence {
        let source = evidence.source.trim();
        if !source.is_empty() {
            let source_file = source.split(':').next().unwrap_or(source).trim();
            if !source_file.is_empty()
                && source_file != file
                && normalize_repo_path(source_file) != normalize_repo_path(file)
            {
                continue;
            }
        }
        let detail = normalize_source_evidence(&evidence.detail);
        if detail.chars().count() < 8 || !content_normalized.contains(&detail) {
            continue;
        }

        if let Some(start) = finding.start_line {
            let end = finding.end_line.unwrap_or(start).max(start);
            let from = start.saturating_sub(1) as usize;
            let to = (end as usize).min(lines.len());
            let window = normalize_source_evidence(&lines[from..to].join("\n"));
            if !window.contains(&detail) && !detail.contains(&window) {
                continue;
            }
        }
        matched = true;
        break;
    }

    if !matched {
        return Err(format!(
            "The agent's quoted source evidence could not be reproduced from `{file}` exactly enough to trust the claim."
        ));
    }
    Ok(())
}

fn valid_runtime_evidence(finding: &Finding) -> bool {
    finding.evidence.iter().any(|evidence| {
        if !evidence.is_kind(super::scan::EvidenceKind::Runtime) {
            return false;
        }
        let detail = evidence.detail.to_ascii_lowercase();
        let source = evidence.source.to_ascii_lowercase();
        detail.contains("status=")
            && detail.contains("expected=")
            && detail.contains("observed=")
            && (source.contains("http") || source.contains("/"))
    })
}

fn normalize_repo_path(path: &str) -> String {
    path.trim().trim_start_matches("./").replace('\\', "/")
}

fn normalize_source_evidence(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn short_title(title: &str) -> String {
    title.chars().take(48).collect()
}

/// Applies KEV enrichment, dedupes/numbers, scores, computes coverage, and
/// writes the summary and final review from the numbers — introducing no new
/// finding.
fn finalize(
    scan: &mut ScanRecord,
    plan: &StagePlan,
    host: &dyn ScanHost,
    evaluated: &EvaluatedStages,
    deps_scanned: u32,
) {
    filter_generated_artifact_findings(scan);
    // Quick scans may not schedule the second-model verification stage. Even in
    // that mode, no agent-produced claim is allowed to become a visible
    // review-only `Likely` result until its file/line/quote can be reproduced
    // directly from the repository.
    validate_detected_agent_findings(scan, host);

    // Promote any still-Detected findings (e.g. no verification stage in this
    // mode) using the deterministic evidence policy. An agent's prose cannot
    // manufacture a Confirmed status.
    for finding in scan.findings.iter_mut() {
        if finding.status == FindingStatus::Detected {
            let inferred = scan::status_from_evidence(finding);
            finding.status = if inferred == FindingStatus::Unconfirmed {
                FindingStatus::Likely
            } else {
                inferred
            };
        }
    }

    // Quick is deliberately a local build/source check, not a dependency
    // security audit. Do not require a network KEV lookup to finish it.
    if scan.mode != ScanMode::Quick {
        match host.kev_cves() {
            Ok(kev) => scanners::apply_kev(&mut scan.findings, &kev),
            Err(reason) => {
                scan.tools_unavailable.push("CISA KEV".to_string());
                scan.checks_skipped
                    .push(format!("KEV enrichment unavailable: {reason}"));
            }
        }
    }
    enrich_mappings(&mut scan.findings);
    scan.findings = scan::finalize(std::mem::take(&mut scan.findings));

    scan.checks_skipped.extend(plan.skipped.iter().cloned());
    scan.checks_skipped.sort();
    scan.checks_skipped.dedup();
    scan.dependencies_checked = deps_scanned;
    scan.coverage = coverage(scan, plan, deps_scanned);
    scan.completion_status = completion_status(scan);
    let breakdown = score_scan(scan, evaluated);
    scan.summary = Some(summarize(scan, &breakdown));
    scan.final_review = Some(final_review(scan, &breakdown));
    scan.breakdown = Some(breakdown);
}

/// Validates and enriches each finding's CWE/OWASP mapping against the bundled
/// knowledge catalog: a CWE id is normalised to its canonical form and its
/// OWASP category filled in when the finding lacks one, and a bogus OWASP id is
/// dropped rather than shown. Deterministic — the catalog is the authority, not
/// the agent's own guess.
fn enrich_mappings(findings: &mut [Finding]) {
    use super::knowledge;
    for finding in findings.iter_mut() {
        if let Some(entry) = finding.cwe_id.as_deref().and_then(knowledge::cwe) {
            finding.cwe_id = Some(entry.id.clone());
            if finding.owasp_category.is_none() {
                if let Some(owasp) = knowledge::owasp_for_cwe(&entry.id) {
                    finding.owasp_category = Some(owasp.id.clone());
                }
            }
        }
        // Canonicalise a supplied OWASP id ("A03" → "A03:2021"); drop unknowns.
        if let Some(raw) = finding.owasp_category.clone() {
            finding.owasp_category = knowledge::owasp(&raw).map(|category| category.id.clone());
        }
    }
}

fn coverage(scan: &ScanRecord, plan: &StagePlan, deps_scanned: u32) -> Vec<scan::CoverageRow> {
    // Investigation and deterministic source checks add rows before final
    // scoring. Keep those rows when rebuilding the stage-derived rows here.
    let mut rows: Vec<scan::CoverageRow> = scan
        .coverage
        .iter()
        .filter(|row| {
            !matches!(
                row.label.as_str(),
                "Dependencies" | "Security stages" | "Functional flows"
            )
        })
        .cloned()
        .collect();
    // Dependencies: manifests discovered vs actually scanned by a tool.
    let manifests = scan.profile.manifests.len() as u32;
    if manifests > 0 {
        rows.push(scan::CoverageRow {
            label: "Dependencies".into(),
            discovered: manifests,
            inspected: deps_scanned.min(manifests),
        });
    }
    // Security stages: planned vs completed. The autonomous investigation is
    // the security pipeline now; dependency scanning feeds it observations.
    let planned_security = plan
        .stages
        .iter()
        .filter(|s| matches!(s.kind, StageKind::Dependency | StageKind::Investigation))
        .count() as u32;
    let done_security = scan
        .stages
        .iter()
        .filter(|s| s.state == StageState::Complete)
        .filter(|s| matches!(s.id.as_str(), "dependency" | "investigation"))
        .count() as u32;
    if planned_security > 0 {
        rows.push(scan::CoverageRow {
            label: "Security stages".into(),
            discovered: planned_security,
            inspected: done_security,
        });
    }
    // Functional stages.
    let planned_fn = plan
        .stages
        .iter()
        .filter(|s| {
            matches!(
                s.kind,
                StageKind::FrontendQa | StageKind::Backend | StageKind::Runtime
            )
        })
        .count() as u32;
    let done_fn = scan
        .stages
        .iter()
        .filter(|s| s.state == StageState::Complete)
        .filter(|s| matches!(s.id.as_str(), "frontend" | "backend" | "runtime"))
        .count() as u32;
    if planned_fn > 0 {
        rows.push(scan::CoverageRow {
            label: "Functional flows".into(),
            discovered: planned_fn,
            inspected: done_fn,
        });
    }
    rows
}

/// Computes one transparent coverage percentage from raw discovered/inspected
/// counts. Rows with no denominator do not inflate the result.
pub fn coverage_percent(rows: &[scan::CoverageRow]) -> Option<u8> {
    let discovered: u64 = rows.iter().map(|row| u64::from(row.discovered)).sum();
    if discovered == 0 {
        return None;
    }
    let inspected: u64 = rows
        .iter()
        .map(|row| u64::from(row.inspected.min(row.discovered)))
        .sum();
    Some(((inspected.saturating_mul(100) / discovered).min(100)) as u8)
}

/// Maps the measured scan state to the report outcome shown to users. A
/// successful workflow with missing scanners or skipped stages is limited.
/// Low coverage indicates an intentionally bounded scan, not a workflow that
/// stopped early. A failed stage or no evaluated evidence is genuinely partial.
pub fn completion_status(scan: &ScanRecord) -> ScanCompletionStatus {
    if scan.status == ScanStatus::Failed {
        return ScanCompletionStatus::Failed;
    }
    let failed_stage = scan
        .stages
        .iter()
        .any(|stage| stage.state == StageState::Failed);
    let coverage = coverage_percent(&scan.coverage);
    let inspected_anything = scan.coverage.iter().any(|row| row.inspected > 0)
        || scan.command_checks.iter().any(|check| {
            matches!(check.status, CommandCheckStatus::Passed | CommandCheckStatus::Failed)
        });
    if failed_stage || !inspected_anything {
        return ScanCompletionStatus::Partial;
    }
    if coverage.is_none()
        || coverage.is_some_and(|value| value < 100)
        || scan.profile.discovery.is_partial()
        || !scan.tools_unavailable.is_empty()
        || !scan.checks_skipped.is_empty()
        || (scan.mode != ScanMode::Quick && scan.runtime_target.is_none())
    {
        ScanCompletionStatus::CompleteWithLimitations
    } else {
        ScanCompletionStatus::Complete
    }
}

fn summarize(scan: &ScanRecord, breakdown: &scan::ScoreBreakdown) -> String {
    let [risk_critical, risk_high, risk_medium, risk_low, _risk_info, risk_unknown] =
        scan.severity_counts();
    let confirmed_critical = confirmed_count(scan, Severity::Critical);
    let confirmed_high = confirmed_count(scan, Severity::High);
    let confirmed_medium = confirmed_count(scan, Severity::Medium);
    let confirmed_low = confirmed_count(scan, Severity::Low);
    let review_critical = review_only_count(scan, Severity::Critical);
    let review_high = review_only_count(scan, Severity::High);
    let review_medium = review_only_count(scan, Severity::Medium);
    let review_low = review_only_count(scan, Severity::Low);
    let inventory = if scan.files_analyzed > 5_000 {
        format!("at least {} inventoried source file(s)", scan.files_analyzed)
    } else {
        format!("{} inventoried source file(s)", scan.files_analyzed)
    };
    let mut text = format!("ProofCheck ran a {:?} scan on a project with {inventory}", scan.mode);
    if let Some(source) = scan.coverage.iter().find(|row| row.label == "Static source checks") {
        text.push_str(&format!("; static rules inspected {} of {} inventoried source file(s)", source.inspected, source.discovered));
    }
    if scan.dependencies_checked > 0 {
        text.push_str(&format!(" and {} manifest(s)", scan.dependencies_checked));
    }
    text.push_str(". ");
    if risk_critical > 0 {
        text.push_str(&format!(
            "{risk_critical} risk-weighted critical issue(s), including {confirmed_critical} confirmed. "
        ));
    } else {
        text.push_str("No risk-weighted critical issues were detected within the tested scope. ");
    }
    if risk_high + risk_medium + risk_low > 0 {
        text.push_str(&format!(
            "Risk-weighted: {risk_high} high, {risk_medium} medium, {risk_low} low. "
        ));
    }
    if confirmed_high + confirmed_medium + confirmed_low > 0 {
        text.push_str(&format!(
            "Confirmed evidence: {confirmed_high} high, {confirmed_medium} medium, {confirmed_low} low. "
        ));
    }
    if review_critical + review_high + review_medium + review_low > 0 {
        text.push_str(&format!(
            "Needs-review hypotheses: {review_critical} critical, {review_high} high, {review_medium} medium, {review_low} low; confidence-adjusted risk is included in the score. "
        ));
    }
    if risk_unknown > 0 {
        text.push_str(&format!(
            "{risk_unknown} risk-weighted finding(s) have unknown/unrated severity and are not assigned a guessed penalty. "
        ));
    }
    if !scan.tools_unavailable.is_empty() {
        text.push_str(&format!(
            "Tools unavailable: {}. ",
            scan.tools_unavailable.join(", ")
        ));
    }
    if scan.completion_status == ScanCompletionStatus::Complete
        && breakdown.verdict != scan::Verdict::Inconclusive
    {
        text.push_str(&format!("Launch score {}/100.", breakdown.launch_score));
    } else if scan.completion_status == ScanCompletionStatus::CompleteWithLimitations {
        text.push_str("Launch readiness score unavailable because some areas were outside this check's tested scope.");
    } else {
        text.push_str("Launch score unavailable because required checks did not finish.");
    }
    text
}

fn confirmed_count(scan: &ScanRecord, severity: Severity) -> usize {
    scan.findings
        .iter()
        .filter(|finding| {
            finding.severity == severity
                && finding.status == FindingStatus::Confirmed
                && !finding.triage.suppresses()
        })
        .count()
}

fn review_only_count(scan: &ScanRecord, severity: Severity) -> usize {
    scan.findings
        .iter()
        .filter(|finding| {
            finding.severity == severity
                && !finding.triage.suppresses()
                && finding.status.is_review_only()
        })
        .count()
}

/// The final review, written only from the structured results — it never names
/// an issue the findings do not contain.
fn final_review(scan: &ScanRecord, breakdown: &scan::ScoreBreakdown) -> String {
    let [risk_critical, risk_high, _risk_medium, _risk_low, _risk_info, risk_unknown] =
        scan.severity_counts();
    let confirmed_critical = confirmed_count(scan, Severity::Critical);
    let confirmed_high = confirmed_count(scan, Severity::High);
    let confirmed_medium = confirmed_count(scan, Severity::Medium);
    let review_critical = review_only_count(scan, Severity::Critical);
    let review_high = review_only_count(scan, Severity::High);
    let review_medium = review_only_count(scan, Severity::Medium);
    let verdict_phrase = match breakdown.verdict {
        scan::Verdict::Inconclusive if scan.mode == ScanMode::Quick => "Quick Check finished its selected checks; launch readiness was not assessed in this mode",
        scan::Verdict::Inconclusive => "The available evidence cannot establish launch readiness",
        scan::Verdict::ReadyToLaunch => "ProofCheck found no blocking issues in the tested scope; this does not establish that the project is free of other issues",
        scan::Verdict::ReadyWithWarnings => "ProofCheck found warnings in the tested scope that need review before release",
        scan::Verdict::NotReady => "ProofCheck does not currently recommend launching this project",
        scan::Verdict::BlockedByCritical => "ProofCheck blocks this launch on a confirmed critical issue",
    };
    let mut text = format!("{verdict_phrase}. ");

    // What passed.
    let build_failure = scan
        .findings
        .iter()
        .any(|f| f.category == Category::Build && f.counts());
    let build_evaluated = breakdown.categories.iter().any(|category| {
        category.category == scan::ScoreCategory::BuildHealth && category.score.is_some()
    });
    if build_failure {
        text.push_str(
            "A production build or type-check command failed with a recorded non-zero exit. ",
        );
    } else if build_evaluated {
        text.push_str(
            "The build/type-check verification that ran produced no confirmed blocking failure. ",
        );
    } else {
        text.push_str(
            "Build/type-check verification did not complete, so ProofCheck makes no build-success claim. ",
        );
    }

    if risk_critical + risk_high == 0 {
        text.push_str("No risk-weighted critical or high issues remain in the tested scope. ");
    } else if confirmed_critical + confirmed_high == 0 {
        text.push_str(&format!(
            "{risk_critical} critical and {risk_high} high risk-weighted issue(s) remain; {review_critical} critical and {review_high} high hypothesis/hypotheses are review-only, and none are confirmed. "
        ));
    } else {
        text.push_str(&format!(
            "{confirmed_critical} confirmed critical and {confirmed_high} confirmed high issue(s) remain"
        ));
        if review_critical + review_high > 0 {
            text.push_str(&format!(
                ", plus {review_critical} review-only critical and {review_high} review-only high hypothesis/hypotheses"
            ));
        }
        if let Some(top) = scan
            .findings
            .iter()
            .find(|f| f.counts() && matches!(f.severity, Severity::Critical | Severity::High))
        {
            text.push_str(&format!(
                ", the most serious being “{}”",
                short_title(&top.title)
            ));
        }
        text.push_str(". ");
    }
    if confirmed_medium > 0 {
        text.push_str(&format!(
            "{confirmed_medium} confirmed medium issue(s) are worth addressing. "
        ));
    }
    if review_medium > 0 {
        text.push_str(&format!(
            "{review_medium} medium hypothesis/hypotheses remain review-only. "
        ));
    }
    if risk_unknown > 0 {
        text.push_str(&format!(
            "{risk_unknown} risk-weighted finding(s) are unrated; ProofCheck did not invent a severity for them. "
        ));
    }

    // Honesty about scope.
    if !scan.tools_unavailable.is_empty() || !scan.checks_skipped.is_empty() {
        text.push_str(
            "Security testing cannot prove the absence of vulnerabilities; some checks did not run in this scan. ",
        );
    }
    match breakdown.verdict {
        scan::Verdict::ReadyToLaunch => {}
        _ => text.push_str("Fix the findings above and re-run the affected checks before release."),
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proofcheck::discovery::{ProjectProfile, ProjectType};
    use crate::proofcheck::plan::build_plan;
    use std::cell::RefCell;

    fn web_profile() -> ProjectProfile {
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
            manifests: vec!["package.json".into(), "package-lock.json".into()],
            evidence: vec![],
            discovery: Default::default(),
        }
    }

    /// A host that returns canned outputs and records emits.
    struct FakeHost {
        clock: RefCell<u64>,
        build_ok: bool,
        agent_answer: Option<String>,
        source_text: Option<String>,
        artifact_text: Option<String>,
        osv_available: bool,
        osv_output: Option<String>,
        emits: RefCell<u32>,
    }

    impl ScanHost for FakeHost {
        fn now(&self) -> u64 {
            let mut c = self.clock.borrow_mut();
            *c += 1;
            *c
        }
        fn cancelled(&self) -> bool {
            false
        }
        fn emit(&self, _scan: &ScanRecord) {
            *self.emits.borrow_mut() += 1;
        }
        fn git_status(&self) -> Option<String> {
            Some(String::new())
        }
        fn run_command(&self, _p: &str, _a: &[String], _t: u64) -> CommandOutcome {
            if self.build_ok {
                CommandOutcome {
                    ran: true,
                    code: Some(0),
                    signal: None,
                    timed_out: false,
                    cancelled: false,
                    missing_executable: false,
                    blocked: false,
                    duration_ms: 1,
                    stdout: "ok".into(),
                    stderr: String::new(),
                }
            } else {
                CommandOutcome {
                    ran: true,
                    code: Some(1),
                    signal: None,
                    timed_out: false,
                    cancelled: false,
                    missing_executable: false,
                    blocked: false,
                    duration_ms: 1,
                    stdout: String::new(),
                    stderr: "error TS2304: cannot find name".into(),
                }
            }
        }
        fn scanner_available(&self, name: &str) -> bool {
            name == "osv-scanner" && self.osv_available
        }
        fn run_scanner(&self, _p: &str, _a: &[String], _t: u64) -> CommandOutcome {
            match self.osv_output.clone() {
                Some(stdout) => CommandOutcome {
                    ran: true,
                    code: Some(0),
                    signal: None,
                    timed_out: false,
                    cancelled: false,
                    missing_executable: false,
                    blocked: false,
                    duration_ms: 1,
                    stdout,
                    stderr: String::new(),
                },
                None => CommandOutcome {
                    ran: false,
                    code: None,
                    signal: None,
                    timed_out: false,
                    cancelled: false,
                    missing_executable: false,
                    blocked: false,
                    duration_ms: 1,
                    stdout: String::new(),
                    stderr: "scanner did not run".into(),
                },
            }
        }
        fn run_agent(&self, _prompt: &str, _t: u64) -> Result<String, AgentRunFailure> {
            self.agent_answer
                .clone()
                .ok_or(AgentRunFailure::Unavailable)
        }
        fn context_for(&self, _kind: StageKind) -> String {
            "src/app.ts".into()
        }
        fn source_file_count(&self) -> u32 {
            42
        }
        fn project_dir(&self) -> &std::path::Path {
            std::path::Path::new("/fake/project")
        }
        fn authorized_target(&self) -> Option<super::super::tools::AuthorizedTarget> {
            None
        }
        fn source_files(&self, _max: usize) -> Vec<String> {
            vec!["src/app.ts".into()]
        }
        fn artifact_files(&self, _max: usize) -> Vec<String> {
            self.artifact_text
                .as_ref()
                .map(|_| vec!["dist/assets/app.js".into()])
                .unwrap_or_default()
        }
        fn read_file(&self, path: &str) -> Option<String> {
            if path.starts_with("dist/") {
                self.artifact_text.clone()
            } else {
                self.source_text.clone()
            }
        }
        fn search_code(&self, _pattern: &str) -> Vec<String> {
            Vec::new()
        }
        fn send_authorized_local_request(&self, _m: &str, _p: &str) -> Option<String> {
            None
        }
        fn stop_local_target(&self) {}
    }

    fn new_scan(mode: ScanMode) -> (ScanRecord, StagePlan) {
        let profile = web_profile();
        let plan = build_plan(&profile, mode);
        let scan = ScanRecord {
            id: "scan_1".into(),
            workspace_id: "ws_1".into(),
            number: 1,
            mode,
            status: ScanStatus::Queued,
            completion_status: ScanCompletionStatus::CompleteWithLimitations,
            profile,
            started_at: 0,
            finished_at: None,
            stages: plan.initial_stages(),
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
        };
        (scan, plan)
    }

    fn command_outcome(stderr: &str) -> CommandOutcome {
        CommandOutcome {
            ran: true,
            code: Some(1),
            signal: None,
            timed_out: false,
            cancelled: false,
            missing_executable: false,
            blocked: false,
            duration_ms: 5,
            stdout: String::new(),
            stderr: stderr.to_string(),
        }
    }

    #[test]
    fn actual_build_or_test_failures_are_not_mistaken_for_missing_scripts() {
        let build = PlannedCommand {
            label: "npm run build".into(),
            kind: CommandKind::Build,
            program: "npm".into(),
            args: vec!["run".into(), "build".into()],
            essential: true,
        };
        let test = PlannedCommand {
            label: "npm test".into(),
            kind: CommandKind::Test,
            program: "npm".into(),
            args: vec!["test".into()],
            essential: false,
        };
        for (command, output) in [
            (&build, "sh: next: command not found"),
            (&build, "Error: unknown command in generated build output"),
            (&build, "Build step failed: no such artifact"),
            (&test, "Error: no test specified"),
        ] {
            let outcome = command_outcome(output);
            assert!(!is_missing_script(&outcome, command), "{output}");
            assert_eq!(outcome.status(is_missing_script(&outcome, command)), CommandCheckStatus::Failed);
        }
    }

    #[test]
    fn only_explicit_missing_package_manager_scripts_are_unverified() {
        let build = PlannedCommand {
            label: "npm run build".into(),
            kind: CommandKind::Build,
            program: "npm".into(),
            args: vec!["run".into(), "build".into()],
            essential: true,
        };
        for output in [
            "npm error Missing script: \"build\"",
            "ERR_PNPM_NO_SCRIPT Missing script: build",
            "error Command \"build\" not found.",
        ] {
            let outcome = command_outcome(output);
            assert!(is_missing_script(&outcome, &build), "{output}");
            assert_eq!(outcome.status(is_missing_script(&outcome, &build)), CommandCheckStatus::NotApplicable);
        }
        let cargo = PlannedCommand { program: "cargo".into(), ..build };
        assert!(!is_missing_script(&command_outcome("no such script"), &cargo));
    }

    #[test]
    fn reported_file_inventory_is_distinct_from_files_actually_inspected() {
        let (mut scan, _) = new_scan(ScanMode::Quick);
        scan.files_analyzed = 5_001;
        scan.coverage.push(scan::CoverageRow {
            label: "Static source checks".into(),
            discovered: 5_001,
            inspected: 800,
        });
        let breakdown = scan::score(&[], &EvaluatedStages::default(), ScanMode::Quick);
        let summary = summarize(&scan, &breakdown);
        assert!(summary.contains("at least 5001 inventoried source file(s)"));
        assert!(summary.contains("static rules inspected 800 of 5001"));
        assert!(!summary.contains("scan across 5001"));
    }

    #[test]
    fn missing_maintainability_assessment_does_not_get_a_perfect_score() {
        let (mut scan, _) = new_scan(ScanMode::Standard);
        scan.status = ScanStatus::Complete;
        scan.stages.push(super::super::scan::Stage {
            id: "review".into(),
            label: "Review".into(),
            state: StageState::Complete,
            activity: "Complete".into(),
            findings: 0,
        });
        let evaluated = evaluated_from_stages(&scan);
        assert!(!evaluated.maintainability);
        let breakdown = score_scan(&scan, &evaluated);
        assert!(breakdown.categories.iter().any(|category| {
            category.category == scan::ScoreCategory::Maintainability && category.score.is_none()
        }));
    }

    #[test]
    fn summary_withholds_provisional_score_for_incomplete_check() {
        let (mut scan, _) = new_scan(ScanMode::Quick);
        let incomplete = scan::score(&[], &EvaluatedStages::default(), ScanMode::Quick);
        assert!(summarize(&scan, &incomplete).contains("Launch readiness score unavailable"));

        scan.completion_status = ScanCompletionStatus::Complete;
        let complete = scan::score(
            &[],
            &EvaluatedStages {
                build: true,
                tests: true,
                runtime: true,
                functionality: true,
                security: true,
                configuration: true,
                maintainability: true,
            },
            ScanMode::Quick,
        );
        assert!(summarize(&scan, &complete).contains("Launch score 100/100"));
    }

    #[test]
    fn infer_commands_for_ts_npm_project() {
        let commands = infer_commands(&web_profile(), ScanMode::Standard);
        assert!(commands.iter().any(|c| c.kind == CommandKind::Build));
        assert!(commands.iter().any(|c| c.kind == CommandKind::Typecheck));
        assert!(commands.iter().any(|c| c.kind == CommandKind::Test));
        // Quick drops the non-essential test command.
        let quick = infer_commands(&web_profile(), ScanMode::Quick);
        assert!(!quick.iter().any(|c| c.kind == CommandKind::Test));
    }

    #[test]
    fn cargo_commands_target_a_nested_manifest() {
        let mut profile = web_profile();
        profile.package_managers = vec!["cargo".into()];
        profile.languages = vec!["Rust".into()];
        profile.manifests = vec!["src-tauri/Cargo.toml".into()];
        let commands = infer_commands(&profile, ScanMode::Standard);
        let build = commands
            .iter()
            .find(|command| command.kind == CommandKind::Build)
            .expect("cargo build command");
        assert_eq!(
            build.args,
            vec!["build", "--manifest-path", "src-tauri/Cargo.toml"]
        );
    }

    #[test]
    fn ambiguous_root_node_package_managers_are_not_guessed() {
        let mut profile = web_profile();
        profile.package_managers = vec!["npm".into(), "pnpm".into()];
        profile.manifests = vec![
            "package.json".into(),
            "package-lock.json".into(),
            "pnpm-lock.yaml".into(),
        ];
        let commands = infer_commands(&profile, ScanMode::Standard);
        assert!(!commands
            .iter()
            .any(|command| matches!(command.program.as_str(), "npm" | "pnpm" | "yarn")));
        assert!(command_inference_warnings(&profile)
            .iter()
            .any(|warning| warning.contains("refused to guess")));
    }

    #[test]
    fn missing_build_commands_are_marked_skipped_not_complete() {
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: None,
            source_text: None,
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Quick);
        scan.profile.package_managers.clear();
        scan.profile.manifests.clear();

        drive(&mut scan, &plan, &host);

        let build_stage = scan
            .stages
            .iter()
            .find(|stage| stage.id == "build-test")
            .expect("build stage");
        assert_eq!(build_stage.state, StageState::Skipped);
        assert_eq!(
            build_stage.activity,
            "No supported build/test command selected"
        );
        assert!(scan.timeline.iter().any(|event| event
            .message
            .contains("command verification remains untested")));
    }

    #[test]
    fn root_node_lockfile_wins_over_a_nested_package_manager() {
        let mut profile = web_profile();
        profile.package_managers = vec!["npm".into(), "pnpm".into()];
        profile.manifests = vec![
            "package.json".into(),
            "pnpm-lock.yaml".into(),
            "apps/legacy/package-lock.json".into(),
        ];
        let commands = infer_commands(&profile, ScanMode::Standard);
        assert!(commands.iter().any(|command| command.program == "pnpm"));
        assert!(!commands.iter().any(|command| command.program == "npm"));
    }

    #[test]
    fn sibling_nested_cargo_manifests_are_not_arbitrarily_selected() {
        let mut profile = web_profile();
        profile.package_managers = vec!["cargo".into()];
        profile.languages = vec!["Rust".into()];
        profile.manifests = vec!["apps/one/Cargo.toml".into(), "apps/two/Cargo.toml".into()];
        let commands = infer_commands(&profile, ScanMode::Standard);
        assert!(!commands.iter().any(|command| command.program == "cargo"));
        assert!(command_inference_warnings(&profile)
            .iter()
            .any(|warning| warning.contains("refused to choose one workspace")));
    }

    #[test]
    fn partial_repository_discovery_disables_positive_launch_verdicts() {
        let (mut scan, _plan) = new_scan(ScanMode::Full);
        scan.profile.discovery.malformed_manifests = vec!["package.json".into()];
        let evaluated = EvaluatedStages {
            build: true,
            tests: true,
            runtime: true,
            functionality: true,
            security: true,
            configuration: true,
            maintainability: true,
        };
        let breakdown = score_scan(&scan, &evaluated);
        assert_eq!(breakdown.verdict, scan::Verdict::Inconclusive);
    }

    #[test]
    fn clean_full_scan_no_runtime_completes_and_scores() {
        // No agent runtime, build passes, no scanner. Deterministic-only scan.
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: None,
            source_text: None,
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Full);
        drive(&mut scan, &plan, &host);
        assert_eq!(scan.status, ScanStatus::Complete);
        assert!(scan.breakdown.is_some());
        // Build passed, no findings, but the absence of an authorized runtime
        // and dependency tools keeps the clean partial scan below a broad
        // clean scan.
        let breakdown = scan.breakdown.as_ref().unwrap();
        assert!(breakdown.launch_score < 100);
        assert!(breakdown
            .coverage_pct
            .is_some_and(|coverage| coverage < 100));
        // Agent stages recorded as skipped (no runtime).
        assert!(scan.checks_skipped.iter().any(|c| c.contains("Agent")));
        // Unavailable optional scanners are surfaced as incomplete coverage,
        // never as a completed security check.
        assert!(scan
            .stages
            .iter()
            .any(|stage| stage.id == "dependency" && stage.state == StageState::Skipped));
        assert!(scan
            .tools_unavailable
            .iter()
            .any(|tool| tool == "osv-scanner"));
        assert!(scan.tools_unavailable.iter().any(|tool| tool == "trivy"));
        assert!(scan.tools_unavailable.iter().any(|tool| tool == "CISA KEV"));
        assert_eq!(scan.completion_status, ScanCompletionStatus::CompleteWithLimitations);
        assert!(scan
            .coverage
            .iter()
            .any(|row| row.label == "Static source checks"));
        // Never claims security is complete when it could not run agents.
        assert!(scan.final_review.as_ref().unwrap().contains("cannot prove"));
    }

    #[test]
    fn bounded_quick_check_finishes_with_explicit_scope_limitations() {
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: None,
            source_text: Some("export const safe = true;".into()),
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Quick);
        drive(&mut scan, &plan, &host);
        // One inspected source out of 42 is below the old 50% cutoff, but
        // the scheduled stages completed; only the scan's breadth is limited.
        assert_eq!(coverage_percent(&scan.coverage), Some(4));
        assert_eq!(scan.status, ScanStatus::Complete);
        assert_eq!(scan.completion_status, ScanCompletionStatus::CompleteWithLimitations);
        assert!(scan.stages.iter().all(|stage| stage.state == StageState::Complete));
        assert!(!scan.tools_unavailable.iter().any(|tool| tool == "CISA KEV"));
        assert_eq!(scan.breakdown.as_ref().unwrap().verdict, scan::Verdict::Inconclusive);
        assert!(scan.summary.as_ref().unwrap().contains("outside this check's tested scope"));
    }

    #[test]
    fn no_checked_evidence_remains_partial_even_when_stage_loop_finishes() {
        let (mut scan, _) = new_scan(ScanMode::Quick);
        scan.status = ScanStatus::Complete;
        scan.stages = vec![scan::Stage {
            id: "review".into(), label: "Review".into(),
            state: StageState::Complete, activity: "Complete".into(), findings: 0,
        }];
        assert_eq!(completion_status(&scan), ScanCompletionStatus::Partial);
        scan.coverage.push(scan::CoverageRow {
            label: "Static source checks".into(), discovered: 5000, inspected: 800,
        });
        assert_eq!(completion_status(&scan), ScanCompletionStatus::CompleteWithLimitations);
        scan.stages[0].state = StageState::Failed;
        assert_eq!(completion_status(&scan), ScanCompletionStatus::Partial);
    }

    #[test]
    fn every_scan_mode_runs_the_redacted_source_checks() {
        for mode in [ScanMode::Quick, ScanMode::Standard, ScanMode::Full] {
            let host = FakeHost {
                clock: RefCell::new(0),
                build_ok: true,
                agent_answer: None,
                source_text: Some("const API_KEY = 'sk-live-1234567890';".into()),
                artifact_text: Some("window.__config = { apiKey: 'ghp_1234567890abcdef' };".into()),
                osv_available: false,
                osv_output: None,
                emits: RefCell::new(0),
            };
            let (mut scan, plan) = new_scan(mode);
            drive(&mut scan, &plan, &host);
            assert!(scan
                .findings
                .iter()
                .any(|finding| finding.code == "source:provider-token"));
            assert!(scan
                .coverage
                .iter()
                .any(|row| row.label == "Static source checks" && row.inspected == 1));
            assert!(scan.coverage.iter().any(|row| {
                row.label == "Built artifacts (bounded sample)" && row.inspected == 1
            }));
            assert!(scan
                .findings
                .iter()
                .any(|finding| { finding.file.as_deref() == Some("dist/assets/app.js") }));
        }
    }

    #[test]
    fn failed_build_blocks_the_launch() {
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: false,
            agent_answer: None,
            source_text: None,
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Quick);
        drive(&mut scan, &plan, &host);
        assert_eq!(scan.status, ScanStatus::Complete);
        let breakdown = scan.breakdown.as_ref().unwrap();
        // A failed build is a confirmed Critical → blocked.
        assert_eq!(breakdown.verdict, scan::Verdict::BlockedByCritical);
        assert!(breakdown.launch_score < 100);
        assert_eq!(
            breakdown
                .categories
                .iter()
                .find(|category| category.category == scan::ScoreCategory::AutomatedTests)
                .and_then(|category| category.score),
            None
        );
        assert!(scan
            .findings
            .iter()
            .any(|f| f.category == Category::Build && f.counts()));
        let rescored = scan::score_with_coverage(
            &scan.findings,
            &evaluated_from_stages(&scan),
            scan.mode,
            coverage_percent(&scan.coverage),
        );
        assert_eq!(rescored.launch_score, breakdown.launch_score);
        assert_eq!(rescored.verdict, breakdown.verdict);
    }

    #[test]
    fn scanner_findings_are_high_confidence_and_counted_without_claiming_reachability() {
        let osv = r#"{"results":[{"source":{"path":"package-lock.json"},"packages":[{"package":{"name":"lodash","version":"4.17.11","ecosystem":"npm"},"vulnerabilities":[{"id":"GHSA-1","aliases":["CVE-2019-10744"],"summary":"Prototype pollution","database_specific":{"severity":"HIGH"},"affected":[{"ranges":[{"events":[{"fixed":"4.17.12"}]}]}]}]}]}]}"#;
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: None,
            source_text: None,
            artifact_text: None,
            osv_available: true,
            osv_output: Some(osv.to_string()),
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Standard);
        drive(&mut scan, &plan, &host);
        let dep = scan
            .findings
            .iter()
            .find(|f| f.category == Category::Dependency)
            .unwrap();
        assert_eq!(dep.status, FindingStatus::HighConfidence);
        assert!(dep.counts());
        assert_eq!(scan.dependencies_checked, 1);
        assert!(scan
            .breakdown
            .as_ref()
            .and_then(|breakdown| breakdown.security_score)
            .is_some_and(|score| score < 83));
        assert!(scan.coverage.iter().any(|c| c.label == "Dependencies"));
    }

    #[test]
    fn empty_scanner_report_does_not_claim_manifest_coverage_or_clean_security() {
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: None,
            source_text: None,
            artifact_text: None,
            osv_available: true,
            osv_output: Some(r#"{"results":[]}"#.to_string()),
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Standard);
        drive(&mut scan, &plan, &host);
        assert_eq!(scan.dependencies_checked, 0);
        assert!(scan
            .stages
            .iter()
            .any(|stage| stage.id == "dependency" && stage.state == StageState::Failed));
        assert_eq!(
            scan.breakdown
                .as_ref()
                .and_then(|breakdown| breakdown.security_score),
            None
        );
        assert!(scan.checks_skipped.iter().any(|check| {
            check.contains("did not prove which discovered manifests it inspected")
        }));
    }

    #[test]
    fn agent_findings_are_verified_before_scoring() {
        // Agent reports a high finding; verification refutes it → does not score.
        let agent_finding = r#"{"findings":[{"code":"xss","category":"frontend","title":"Reflected XSS","description":"user input rendered raw","severity":"high","confidence":80,"file":"src/app.ts","recommendation":"escape","evidence":[{"kind":"source","source":"src/app.ts","detail":"innerHTML = req.query.q"}]}]}"#;
        // The same host answers every run_agent; verification returns a decision
        // because parse_verification will look for a "decision" key — this agent
        // answer has none, so verification yields None → Unconfirmed.
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: Some(agent_finding.to_string()),
            source_text: None,
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Full);
        drive(&mut scan, &plan, &host);
        let xss = scan.findings.iter().find(|f| f.code == "xss");
        // It exists as a finding but, unverifiable here, does not count.
        if let Some(f) = xss {
            assert!(!f.counts(), "unverified high finding must not score");
            assert_eq!(f.status, FindingStatus::Unconfirmed);
            assert_eq!(
                f.verification
                    .as_ref()
                    .map(|verification| verification.by.as_str()),
                Some("ProofCheck evidence validator")
            );
        }
    }

    #[test]
    fn source_grounded_agent_claim_reaches_the_independent_verifier() {
        let agent_finding = r#"{"findings":[{"code":"xss","category":"frontend","title":"Reflected XSS","description":"user input rendered raw","severity":"high","confidence":80,"file":"src/app.ts","recommendation":"escape","evidence":[{"kind":"source","source":"src/app.ts","detail":"innerHTML = req.query.q"}]}]}"#;
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: Some(agent_finding.to_string()),
            source_text: Some("export function render(req) { innerHTML = req.query.q; }".into()),
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Full);
        drive(&mut scan, &plan, &host);
        let xss = scan.findings.iter().find(|f| f.code == "xss").unwrap();
        assert_eq!(xss.status, FindingStatus::Unconfirmed);
        assert_eq!(
            xss.verification
                .as_ref()
                .map(|verification| verification.by.as_str()),
            Some("Verification Agent")
        );
    }

    #[test]
    fn deterministic_evidence_stays_high_confidence_when_agent_agrees() {
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: Some(
                r#"{"decision":"confirmed","confidence":99,"rationale":"The source and flow evidence agree."}"#
                    .into(),
            ),
            source_text: Some("req.query.id; db.query('SELECT ' + req.query.id);".into()),
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, _) = new_scan(ScanMode::Full);
        scan.findings.push(Finding {
            id: String::new(),
            code: "taint:sql-injection".into(),
            category: Category::StaticSecurity,
            title: "SQL injection".into(),
            description: "tainted value reaches a query".into(),
            severity: Severity::High,
            severity_source: SeveritySource::Estimated,
            confidence: 94,
            status: FindingStatus::Detected,
            triage: Default::default(),
            file: Some("src/app.ts".into()),
            start_line: Some(1),
            end_line: Some(1),
            cwe_id: None,
            owasp_category: None,
            cve_ids: vec![],
            known_exploited: false,
            scanner_source: None,
            affected_component: None,
            fixed_version: None,
            dependency_scope: None,
            advisory_source: None,
            recommendation: "Use parameters".into(),
            detected_by: "Deterministic analyzer".into(),
            verification: None,
            evidence: vec![
                Evidence {
                    kind: "staticCode".into(),
                    source: "src/app.ts:1".into(),
                    detail: "req.query.id".into(),
                    at: 1,
                },
                Evidence {
                    kind: "dataflow".into(),
                    source: "src/app.ts:1".into(),
                    detail: "req.query.id -> db.query".into(),
                    at: 1,
                },
                Evidence {
                    kind: "controlflow".into(),
                    source: "src/app.ts:1".into(),
                    detail: "reachable branch".into(),
                    at: 1,
                },
            ],
            created_at: 1,
        });
        run_verification(&mut scan, &host, "summary");
        let finding = &scan.findings[0];
        assert_eq!(finding.status, FindingStatus::HighConfidence);
        assert_eq!(
            finding.verification.as_ref().unwrap().decided,
            FindingStatus::Confirmed
        );
        assert!(finding
            .evidence
            .iter()
            .any(|evidence| evidence.kind == "aiReasoning"));
    }

    #[test]
    fn runtime_only_evidence_is_accepted_without_a_repository_file() {
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: None,
            source_text: None,
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let finding = Finding {
            id: String::new(),
            code: "runtime:idor".into(),
            category: Category::Authorization,
            title: "Authorization bypass".into(),
            description: "A standard user received another user's resource".into(),
            severity: Severity::High,
            severity_source: SeveritySource::Estimated,
            confidence: 91,
            status: FindingStatus::Detected,
            triage: Default::default(),
            file: None,
            start_line: None,
            end_line: None,
            cwe_id: Some("CWE-639".into()),
            owasp_category: Some("A01:2021".into()),
            cve_ids: vec![],
            known_exploited: false,
            scanner_source: None,
            affected_component: Some("POST /api/admin/delete".into()),
            fixed_version: None,
            dependency_scope: None,
            advisory_source: None,
            recommendation: "Enforce ownership before lookup".into(),
            detected_by: "Runtime adversary".into(),
            verification: None,
            evidence: vec![Evidence {
                kind: "runtime".into(),
                source: "POST /api/admin/delete".into(),
                detail: "status=200 expected=403 observed=resource returned authenticated_as=standard-user".into(),
                at: 1,
            }],
            created_at: 1,
        };
        assert!(validate_agent_source_evidence(&finding, &host).is_ok());
    }

    #[test]
    fn generated_agent_data_flow_claims_are_removed_before_review() {
        let agent_finding = r#"{"findings":[{"code":"generated-sql","category":"staticSecurity","title":"Generated query pattern","description":"A generated bundle contains database query text","severity":"high","confidence":80,"file":".open-next/server/default/app.html","recommendation":"Review authored source instead","evidence":[{"kind":"source","source":".open-next/server/default/app.html:1","detail":"db.query(req.query.id)"}]}]}"#;
        let host = FakeHost {
            clock: RefCell::new(0),
            build_ok: true,
            agent_answer: Some(agent_finding.to_string()),
            source_text: Some("db.query(req.query.id)".into()),
            artifact_text: None,
            osv_available: false,
            osv_output: None,
            emits: RefCell::new(0),
        };
        let (mut scan, plan) = new_scan(ScanMode::Full);
        drive(&mut scan, &plan, &host);
        assert!(!scan.findings.iter().any(|finding| {
            finding
                .file
                .as_deref()
                .is_some_and(|file| file.contains(".open-next"))
        }));
        assert!(scan.timeline.iter().any(|event| {
            event
                .message
                .contains("only the separate credential-leak pass")
        }));
    }

    #[test]
    fn trivy_generated_artifact_evidence_is_retained_by_relationship_not_detector_name() {
        let mut scan = new_scan(ScanMode::Full).0;
        scan.findings.push(Finding {
            id: String::new(),
            code: "trivy:CVE-2024-0001:demo".into(),
            category: Category::Dependency,
            title: "demo vulnerability".into(),
            description: "scanner evidence".into(),
            severity: Severity::High,
            severity_source: SeveritySource::External,
            confidence: 95,
            status: FindingStatus::Confirmed,
            triage: Default::default(),
            file: Some(".next/server/app.js".into()),
            start_line: None,
            end_line: None,
            cwe_id: None,
            owasp_category: None,
            cve_ids: vec!["CVE-2024-0001".into()],
            known_exploited: false,
            scanner_source: Some("trivy".into()),
            affected_component: Some("demo@1.0.0".into()),
            fixed_version: Some("1.0.1".into()),
            dependency_scope: Some("unknown".into()),
            advisory_source: Some("Trivy".into()),
            recommendation: "upgrade".into(),
            detected_by: "Infrastructure Agent".into(),
            verification: None,
            evidence: vec![Evidence {
                kind: "scanner".into(),
                source: "trivy".into(),
                detail: "CVE-2024-0001".into(),
                at: 1,
            }],
            created_at: 1,
        });
        assert_eq!(filter_generated_artifact_findings(&mut scan), 0);
        assert_eq!(scan.findings.len(), 1);
    }

    #[test]
    fn command_outcome_states_never_turn_unknown_execution_into_passed() {
        let base = CommandOutcome {
            ran: true,
            code: None,
            signal: None,
            timed_out: false,
            cancelled: false,
            missing_executable: false,
            blocked: false,
            duration_ms: 1,
            stdout: String::new(),
            stderr: String::new(),
        };
        assert_eq!(base.status(false), CommandCheckStatus::CommandFailed);
        assert_eq!(
            CommandOutcome {
                timed_out: true,
                ..base.clone()
            }
            .status(false),
            CommandCheckStatus::TimedOut
        );
        assert_eq!(
            CommandOutcome {
                missing_executable: true,
                ran: false,
                ..base.clone()
            }
            .status(false),
            CommandCheckStatus::ToolUnavailable
        );
        assert_eq!(
            CommandOutcome {
                blocked: true,
                ran: false,
                ..base
            }
            .status(false),
            CommandCheckStatus::Blocked
        );
    }

    #[test]
    fn scanner_exit_one_is_completed_but_timeout_and_abnormal_exit_are_not() {
        let completed_with_findings = CommandOutcome {
            ran: true,
            code: Some(1),
            signal: None,
            timed_out: false,
            cancelled: false,
            missing_executable: false,
            blocked: false,
            duration_ms: 12,
            stdout: r#"{"results":[]}"#.into(),
            stderr: String::new(),
        };
        assert_eq!(
            scanner_execution_status(&completed_with_findings),
            CommandCheckStatus::Passed
        );
        assert_eq!(
            scanner_execution_status(&CommandOutcome {
                timed_out: true,
                code: None,
                ..completed_with_findings.clone()
            }),
            CommandCheckStatus::TimedOut
        );
        assert_eq!(
            scanner_execution_status(&CommandOutcome {
                signal: Some(9),
                code: None,
                ..completed_with_findings
            }),
            CommandCheckStatus::CommandFailed
        );
    }

    #[test]
    fn cancel_midway_keeps_findings_without_a_score() {
        struct CancelHost(RefCell<u64>);
        impl ScanHost for CancelHost {
            fn now(&self) -> u64 {
                let mut c = self.0.borrow_mut();
                *c += 1;
                *c
            }
            fn cancelled(&self) -> bool {
                true
            }
            fn emit(&self, _s: &ScanRecord) {}
            fn git_status(&self) -> Option<String> {
                None
            }
            fn run_command(&self, _p: &str, _a: &[String], _t: u64) -> CommandOutcome {
                CommandOutcome {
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
            fn scanner_available(&self, _n: &str) -> bool {
                false
            }
            fn run_scanner(&self, _p: &str, _a: &[String], _t: u64) -> CommandOutcome {
                CommandOutcome {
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
            fn run_agent(&self, _p: &str, _t: u64) -> Result<String, AgentRunFailure> {
                Err(AgentRunFailure::Unavailable)
            }
            fn context_for(&self, _k: StageKind) -> String {
                String::new()
            }
            fn source_file_count(&self) -> u32 {
                0
            }
            fn project_dir(&self) -> &std::path::Path {
                std::path::Path::new("/fake/project")
            }
            fn authorized_target(&self) -> Option<super::super::tools::AuthorizedTarget> {
                None
            }
            fn source_files(&self, _max: usize) -> Vec<String> {
                Vec::new()
            }
            fn read_file(&self, _path: &str) -> Option<String> {
                None
            }
            fn search_code(&self, _pattern: &str) -> Vec<String> {
                Vec::new()
            }
            fn send_authorized_local_request(&self, _m: &str, _p: &str) -> Option<String> {
                None
            }
            fn stop_local_target(&self) {}
        }
        let (mut scan, plan) = new_scan(ScanMode::Full);
        drive(&mut scan, &plan, &CancelHost(RefCell::new(0)));
        assert_eq!(scan.status, ScanStatus::Cancelled);
        assert!(scan.breakdown.is_none());
    }
}
