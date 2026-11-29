//! Automations: scheduled, verified agent runs.
//!
//! An automation is a saved prompt, an agent, a schedule and a verification
//! contract. A run executes the prompt headlessly inside an isolated worktree,
//! runs the project's gate, feeds failures back to the agent for a bounded
//! number of attempts — the ProofLoop — and ends in a state a person can trust:
//! `Passed` only when verification passed and nothing is left to approve,
//! `AwaitingApproval` when verified changes exist, `Failed` otherwise.
//!
//! This module owns the shapes and the pure decisions: schedule arithmetic,
//! validation, the transient bridge into `stack`'s worktree machinery, and
//! proof assembly. Everything that spawns a process or touches the workspace
//! file lives in `lib.rs`, the same split every other feature keeps.

use crate::stack;
use serde::{Deserialize, Serialize};

/// The retry ceiling the user may configure. Attempts are retries + 1.
pub const MAX_RETRIES: u8 = 5;
pub const DEFAULT_RETRIES: u8 = 2;
pub const DEFAULT_MAX_RUNTIME_MS: u64 = 30 * 60 * 1000;
pub const DEFAULT_PRECHECK_TIMEOUT_MS: u64 = 60 * 1000;
/// A missed schedule younger than this still runs when FlagForge AI comes back.
pub const DEFAULT_GRACE_MS: u64 = 12 * 60 * 60 * 1000;
/// The shortest recurring interval. Anything faster is a loop, not a schedule.
pub const MIN_INTERVAL_MINUTES: u32 = 5;
const MAX_NAME_CHARS: usize = 80;
/// Matches the argv ceiling `models` enforces, minus room for retry feedback.
pub const MAX_PROMPT_BYTES: usize = 24 * 1024;
/// How much of the gate's evidence one retry may carry back to the agent.
const FEEDBACK_TAIL_CHARS: usize = 1_200;

fn default_retries() -> u8 {
    DEFAULT_RETRIES
}
fn default_max_runtime() -> u64 {
    DEFAULT_MAX_RUNTIME_MS
}
fn default_precheck_timeout() -> u64 {
    DEFAULT_PRECHECK_TIMEOUT_MS
}
fn default_grace() -> u64 {
    DEFAULT_GRACE_MS
}

#[cfg(windows)]
unsafe extern "C" {
    #[link_name = "_mktime64"]
    fn mktime64(parts: *mut libc::tm) -> i64;
}

#[cfg(unix)]
fn local_time_parts(now_s: libc::time_t) -> Option<libc::tm> {
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now_s, &mut parts).is_null() {
            None
        } else {
            Some(parts)
        }
    }
}

#[cfg(windows)]
fn local_time_parts(now_s: libc::time_t) -> Option<libc::tm> {
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_s(&mut parts, &now_s) != 0 {
            None
        } else {
            Some(parts)
        }
    }
}

#[cfg(unix)]
fn local_time_millis(parts: &mut libc::tm) -> libc::time_t {
    unsafe { libc::mktime(parts) }
}

#[cfg(windows)]
fn local_time_millis(parts: &mut libc::tm) -> libc::time_t {
    unsafe { mktime64(parts) as libc::time_t }
}

/// Whether an attempt starts a fresh agent conversation or continues the last
/// one. Continuation is honoured only where the CLI documents it; everywhere
/// else a retry is fresh, and nothing pretends otherwise.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AutomationSessionMode {
    #[default]
    Fresh,
    Reuse,
}

/// When an automation runs on its own. `days` uses `tm_wday` numbering —
/// 0 is Sunday — and empty means every day. `interval_minutes` replaces the
/// time-of-day entirely when set.
///
/// This is deliberately a struct, not an enum of trigger kinds: the record's
/// `schedule: Option<AutomationSchedule>` is one trigger variant (`None` is
/// manual-only), and future event triggers — a push, a failed proof — add
/// sibling optional fields without rewriting what is stored today.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationSchedule {
    #[serde(default)]
    pub days: Vec<u8>,
    pub hour: u8,
    pub minute: u8,
    #[serde(default)]
    pub interval_minutes: Option<u32>,
}

/// What a run's agent is allowed to do, enforced in Rust when the launch
/// arguments are built — never advisory text in a prompt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationPermissions {
    /// May edit files inside its isolated worktree.
    pub modify_files: bool,
    /// May run the project's own gate commands (build, test, …) itself.
    pub run_gate_commands: bool,
}

impl Default for AutomationPermissions {
    fn default() -> Self {
        Self {
            modify_files: true,
            run_gate_commands: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRecord {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub prompt: String,
    pub runtime_id: String,
    /// When the prompt starts with a FlagForge AI skill command, these pin the
    /// exact source selected by the user. A later run refuses to silently use
    /// a different skill with the same slash command.
    #[serde(default)]
    pub skill_id: Option<String>,
    #[serde(default)]
    pub skill_digest: Option<String>,
    /// A command run in the project root before anything is prepared. A
    /// non-zero exit means "nothing to do" and the run is recorded `Skipped`.
    #[serde(default)]
    pub precheck: Option<String>,
    #[serde(default = "default_precheck_timeout")]
    pub precheck_timeout_ms: u64,
    #[serde(default)]
    pub schedule: Option<AutomationSchedule>,
    /// How stale a missed scheduled run may be and still fire on startup.
    #[serde(default = "default_grace")]
    pub grace_ms: u64,
    #[serde(default)]
    pub session_mode: AutomationSessionMode,
    #[serde(default = "default_retries")]
    pub max_retries: u8,
    #[serde(default = "default_max_runtime")]
    pub max_runtime_ms: u64,
    /// A verification bound: more changed files than this fails the run.
    #[serde(default)]
    pub max_changed_files: Option<u32>,
    #[serde(default)]
    pub permissions: AutomationPermissions,
    pub enabled: bool,
    pub created_at: u64,
    pub updated_at: u64,
    #[serde(default)]
    pub last_run_at: Option<u64>,
    #[serde(default)]
    pub next_run_at: Option<u64>,
}

/// What the renderer may say about an automation. Ids, timestamps and derived
/// scheduling state are deliberately absent — Rust assigns those.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationDraft {
    pub name: String,
    pub project_id: String,
    pub prompt: String,
    pub runtime_id: String,
    #[serde(default)]
    pub skill_id: Option<String>,
    #[serde(default)]
    pub skill_digest: Option<String>,
    #[serde(default)]
    pub precheck: Option<String>,
    #[serde(default)]
    pub precheck_timeout_ms: Option<u64>,
    #[serde(default)]
    pub schedule: Option<AutomationSchedule>,
    #[serde(default)]
    pub grace_ms: Option<u64>,
    #[serde(default)]
    pub session_mode: Option<AutomationSessionMode>,
    #[serde(default)]
    pub max_retries: Option<u8>,
    #[serde(default)]
    pub max_runtime_ms: Option<u64>,
    #[serde(default)]
    pub max_changed_files: Option<u32>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AutomationRunStatus {
    /// Worktree and precheck. Nothing agent-shaped has started.
    Preparing,
    /// The precheck said there is nothing to do. Terminal, and not a failure.
    Skipped,
    /// An agent attempt is executing.
    Running,
    /// The gate is running against what the agent produced.
    Verifying,
    /// Verified changes exist and a person decides what happens to them.
    AwaitingApproval,
    /// Verification passed and there was nothing left to approve.
    Passed,
    Failed,
    Cancelled,
    /// Approved: the attempt was merged into the default branch.
    Approved,
    /// The person threw the changes away. The snapshot commit survives.
    Discarded,
}

impl AutomationRunStatus {
    /// True while the engine still owns the run — and, therefore, while it
    /// blocks another run of the same automation from starting. A run awaiting
    /// approval holds its worktree but is not executing, so the next scheduled
    /// run may proceed beside it.
    pub fn is_live(self) -> bool {
        matches!(
            self,
            AutomationRunStatus::Preparing
                | AutomationRunStatus::Running
                | AutomationRunStatus::Verifying
        )
    }
}

/// One row of a run's story, ordered by `at`. `detail` is the expandable part;
/// the message stays one readable line.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationTimelineEvent {
    pub at: u64,
    /// A fixed vocabulary — `started`, `precheck`, `worktree`, `agent`,
    /// `verification`, `retry`, `limit`, `approval`, `finished` — never prose.
    pub kind: String,
    pub message: String,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationRunRecord {
    pub id: String,
    pub automation_id: String,
    pub project_id: String,
    /// `manual` or `schedule`. A string so future event triggers need no
    /// migration.
    pub trigger: String,
    pub status: AutomationRunStatus,
    /// 1-based. `max_attempts` is retries + 1, frozen at start so a later
    /// settings edit never changes a finished run's story.
    pub attempt: u32,
    pub max_attempts: u32,
    pub started_at: u64,
    #[serde(default)]
    pub finished_at: Option<u64>,
    pub worktree_path: String,
    pub branch: String,
    pub base_commit: String,
    #[serde(default)]
    pub session_id: Option<String>,
    /// The last gate verdict. Evidence lives on disk at each check's
    /// `output_path`; nothing here is fabricated.
    #[serde(default)]
    pub gate: Option<stack::StackGateResult>,
    #[serde(default)]
    pub files_changed: Option<u32>,
    #[serde(default)]
    pub failure_reason: Option<String>,
    /// The scrubbed tail of what the agent reported. A claim, never proof.
    #[serde(default)]
    pub agent_summary: Option<String>,
    /// Reported by the CLI itself where its output format carries cost.
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub snapshot_commit: Option<String>,
    #[serde(default)]
    pub merge_commit: Option<String>,
    pub timeline: Vec<AutomationTimelineEvent>,
}

impl AutomationRunRecord {
    pub fn push_event(&mut self, at: u64, kind: &str, message: &str, detail: Option<String>) {
        self.timeline.push(AutomationTimelineEvent {
            at,
            kind: kind.to_string(),
            message: crate::credentials::redact(message),
            detail: detail.map(|text| crate::credentials::redact(&text)),
        });
    }

    pub fn duration_ms(&self) -> Option<u64> {
        self.finished_at
            .map(|finished| finished.saturating_sub(self.started_at))
    }
}

/// The bridge into `stack`'s worktree machinery. The stack functions an
/// automation borrows — diff, gate, accept, discard, orphan reconciliation —
/// read only the identity, worktree and gate fields, so an automation run can
/// use them without becoming a pane-bound task. The prompt and runtime are
/// deliberately blank: nothing downstream reads them.
pub fn stack_record(run: &AutomationRunRecord) -> stack::StackTaskRecord {
    stack::StackTaskRecord {
        id: run.id.clone(),
        project_id: run.project_id.clone(),
        workspace_configuration_id: String::new(),
        terminal_configuration_id: String::new(),
        prompt: String::new(),
        runtime_id: String::new(),
        worktree_path: run.worktree_path.clone(),
        branch: run.branch.clone(),
        base_commit: run.base_commit.clone(),
        port: None,
        status: stack::StackTaskStatus::Running,
        created_at: run.started_at,
        prepared_ms: None,
        setup_summary: None,
        setup_evidence: None,
        snapshot_commit: run.snapshot_commit.clone(),
        merge_commit: run.merge_commit.clone(),
        gate: run.gate.clone(),
        gate_override: None,
        race_id: None,
        session_id: run.session_id.clone(),
    }
}

/* --- validation --- */

/// Checks a draft and returns the record it would create. `now` and `id` come
/// from the caller so this stays a pure function.
pub fn validate_draft(
    draft: &AutomationDraft,
    id: String,
    now: u64,
) -> Result<AutomationRecord, String> {
    let name = draft.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(format!(
            "An automation needs a name of at most {MAX_NAME_CHARS} characters."
        ));
    }
    let prompt = draft.prompt.trim();
    if prompt.is_empty() {
        return Err("An automation needs a prompt.".to_string());
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err("That prompt is too large to hand to a CLI.".to_string());
    }
    match (&draft.skill_id, &draft.skill_digest) {
        (None, None) => {}
        (Some(skill_id), Some(skill_digest)) => {
            if skill_id.trim().is_empty() || skill_digest.len() != 64 {
                return Err(
                    "A pinned skill needs both a skill id and a 64-character digest.".to_string(),
                );
            }
            if !skill_digest
                .chars()
                .all(|character| character.is_ascii_hexdigit())
            {
                return Err("A pinned skill digest must be hexadecimal.".to_string());
            }
        }
        _ => {
            return Err("A pinned skill needs both a skill id and a digest.".to_string());
        }
    }
    let headless = crate::agents::manifest(&draft.runtime_id)
        .is_some_and(|manifest| manifest.capabilities.headless);
    if !headless {
        return Err(
            "That agent has no documented non-interactive mode, so it cannot run unattended."
                .to_string(),
        );
    }
    if let Some(precheck) = draft.precheck.as_deref() {
        let precheck = precheck.trim();
        if !precheck.is_empty() && crate::verify::runnable(precheck).is_none() {
            return Err(
                "The precheck must be a plain command — no shell operators, no absolute paths."
                    .to_string(),
            );
        }
    }
    if let Some(schedule) = &draft.schedule {
        validate_schedule(schedule)?;
    }
    let max_retries = draft.max_retries.unwrap_or(DEFAULT_RETRIES);
    if max_retries > MAX_RETRIES {
        return Err(format!("Retries are capped at {MAX_RETRIES}."));
    }

    Ok(AutomationRecord {
        id,
        project_id: draft.project_id.clone(),
        name: name.to_string(),
        prompt: prompt.to_string(),
        runtime_id: draft.runtime_id.clone(),
        skill_id: draft.skill_id.clone(),
        skill_digest: draft.skill_digest.clone(),
        precheck: draft
            .precheck
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string),
        precheck_timeout_ms: draft
            .precheck_timeout_ms
            .unwrap_or(DEFAULT_PRECHECK_TIMEOUT_MS)
            .clamp(1_000, 10 * 60 * 1000),
        schedule: draft.schedule.clone(),
        grace_ms: draft.grace_ms.unwrap_or(DEFAULT_GRACE_MS),
        session_mode: draft.session_mode.unwrap_or_default(),
        max_retries,
        max_runtime_ms: draft
            .max_runtime_ms
            .unwrap_or(DEFAULT_MAX_RUNTIME_MS)
            .clamp(60_000, 4 * 60 * 60 * 1000),
        max_changed_files: draft.max_changed_files,
        permissions: AutomationPermissions::default(),
        enabled: true,
        created_at: now,
        updated_at: now,
        last_run_at: None,
        next_run_at: None,
    })
}

fn validate_schedule(schedule: &AutomationSchedule) -> Result<(), String> {
    if schedule.hour > 23 || schedule.minute > 59 {
        return Err("That schedule names a time that does not exist.".to_string());
    }
    if schedule.days.iter().any(|day| *day > 6) {
        return Err("Schedule days are 0 (Sunday) through 6 (Saturday).".to_string());
    }
    if let Some(interval) = schedule.interval_minutes {
        if interval < MIN_INTERVAL_MINUTES {
            return Err(format!(
                "The shortest recurring interval is {MIN_INTERVAL_MINUTES} minutes."
            ));
        }
    }
    Ok(())
}

/* --- schedule arithmetic --- */

/// The next moment this schedule fires after `now_ms`, in epoch milliseconds.
///
/// Time-of-day schedules are computed in the machine's local time through the
/// C library — `mktime` normalises the shifted day and answers DST questions —
/// rather than hand-rolled calendar math.
pub fn next_run_at(schedule: &AutomationSchedule, now_ms: u64) -> Option<u64> {
    if let Some(interval) = schedule.interval_minutes {
        return Some(now_ms + u64::from(interval) * 60_000);
    }
    let now_s = (now_ms / 1000) as libc::time_t;
    for day_shift in 0..=7 {
        let Some(mut parts) = local_time_parts(now_s) else {
            continue;
        };
        parts.tm_mday += day_shift;
        parts.tm_hour = i32::from(schedule.hour);
        parts.tm_min = i32::from(schedule.minute);
        parts.tm_sec = 0;
        // Let the library decide whether the target lands in DST.
        parts.tm_isdst = -1;
        let candidate = local_time_millis(&mut parts);
        if candidate < 0 {
            continue;
        }
        let candidate_ms = (candidate as u64) * 1000;
        let day_allowed =
            schedule.days.is_empty() || schedule.days.contains(&(parts.tm_wday as u8));
        if candidate_ms > now_ms && day_allowed {
            return Some(candidate_ms);
        }
    }
    None
}

/// What the scheduler should do with a due automation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueDecision {
    /// Not due, or manual-only, or disabled.
    Wait,
    /// Fire now.
    Run,
    /// The moment passed longer ago than the grace window allows. Skip it and
    /// aim at the next occurrence rather than running stale work.
    SkipMissed,
}

pub fn due(automation: &AutomationRecord, now_ms: u64) -> DueDecision {
    if !automation.enabled || automation.schedule.is_none() {
        return DueDecision::Wait;
    }
    let Some(next) = automation.next_run_at else {
        return DueDecision::Wait;
    };
    if now_ms < next {
        return DueDecision::Wait;
    }
    if now_ms.saturating_sub(next) <= automation.grace_ms {
        DueDecision::Run
    } else {
        DueDecision::SkipMissed
    }
}

/* --- the ProofLoop's retry feedback --- */

/// What the agent is told on its next attempt: the task again, then exactly
/// what verification said, bounded so the whole thing stays argv-sized.
pub fn feedback_prompt(original: &str, gate: &stack::StackGateResult, attempt: u32) -> String {
    let mut text = String::new();
    text.push_str(original);
    text.push_str("\n\n---\n");
    text.push_str(&format!(
        "Attempt {} failed verification. Fix these and make the checks pass:\n",
        attempt
    ));
    for check in gate.checks.iter().filter(|check| check.status != "passed") {
        text.push_str(&format!("\n{}: {}\n", check.name, check.summary));
        let tail: String = check
            .output_tail
            .chars()
            .rev()
            .take(FEEDBACK_TAIL_CHARS)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        if !tail.trim().is_empty() {
            text.push_str(&tail);
            text.push('\n');
        }
    }
    // Never outgrow what a command line carries; the newest failure matters most.
    if text.len() > MAX_PROMPT_BYTES + 8 * 1024 {
        let mut cut = text.len() - (MAX_PROMPT_BYTES + 8 * 1024);
        while cut < text.len() && !text.is_char_boundary(cut) {
            cut += 1;
        }
        text = format!("…{}", &text[cut..]);
    }
    text
}

/// Reads a headless CLI's JSON envelope out of a captured stream: the result
/// text and, where the CLI reports it, its own measured cost. `None` when the
/// stream holds no such envelope — the caller falls back to the raw tail
/// rather than inventing a summary.
pub fn parse_result_envelope(output: &str) -> Option<(String, Option<f64>)> {
    let start = output.find('{')?;
    let end = output.rfind('}')?;
    let value: serde_json::Value = serde_json::from_str(output.get(start..=end)?).ok()?;
    let text = value.get("result")?.as_str()?.to_string();
    let cost = value
        .get("total_cost_usd")
        .and_then(serde_json::Value::as_f64);
    Some((text, cost))
}

/* --- summary statistics --- */

/// Real history rolled up, never estimated. Powers the Overview panel.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationStats {
    pub total_runs: u32,
    pub passed_runs: u32,
    pub failed_runs: u32,
    pub average_duration_ms: Option<u64>,
    pub last_success_at: Option<u64>,
    pub last_failure_at: Option<u64>,
}

pub fn stats(automation_id: &str, runs: &[AutomationRunRecord]) -> AutomationStats {
    let mut rolled = AutomationStats::default();
    let mut durations: Vec<u64> = Vec::new();
    for run in runs.iter().filter(|run| run.automation_id == automation_id) {
        match run.status {
            AutomationRunStatus::Passed
            | AutomationRunStatus::AwaitingApproval
            | AutomationRunStatus::Approved => {
                rolled.total_runs += 1;
                rolled.passed_runs += 1;
                rolled.last_success_at = rolled
                    .last_success_at
                    .max(Some(run.finished_at.unwrap_or(run.started_at)));
            }
            AutomationRunStatus::Failed => {
                rolled.total_runs += 1;
                rolled.failed_runs += 1;
                rolled.last_failure_at = rolled
                    .last_failure_at
                    .max(Some(run.finished_at.unwrap_or(run.started_at)));
            }
            // A discarded run passed verification before the person said no.
            AutomationRunStatus::Discarded => {
                rolled.total_runs += 1;
                rolled.passed_runs += 1;
            }
            AutomationRunStatus::Skipped | AutomationRunStatus::Cancelled => {
                rolled.total_runs += 1;
            }
            _ => {}
        }
        if let Some(duration) = run.duration_ms() {
            if !run.status.is_live() {
                durations.push(duration);
            }
        }
    }
    if !durations.is_empty() {
        rolled.average_duration_ms = Some(durations.iter().sum::<u64>() / durations.len() as u64);
    }
    rolled
}

/* --- the proof report --- */

/// One check of the proof, straight from the gate. `evidence_path` names the
/// full untruncated log on disk.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofCheck {
    pub name: String,
    pub command: String,
    pub status: String,
    pub summary: String,
    pub duration_ms: u64,
    pub output_tail: String,
    pub evidence_path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProofFile {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
}

/// The structured record of what actually happened. Every field is copied
/// from captured state — nothing here is synthesised for presentation.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AutomationProof {
    pub run_id: String,
    pub automation_name: String,
    pub status: AutomationRunStatus,
    pub verdict: String,
    pub attempts: u32,
    pub max_attempts: u32,
    pub duration_ms: Option<u64>,
    pub started_at: u64,
    pub trigger: String,
    /// Empty when no gate is configured — and the verdict says so plainly.
    pub checks: Vec<ProofCheck>,
    pub files: Vec<ProofFile>,
    pub files_changed: u32,
    pub agent_summary: Option<String>,
    pub cost_usd: Option<f64>,
    pub base_commit: String,
    pub branch: String,
    pub timeline: Vec<AutomationTimelineEvent>,
}

/// Assembles the proof from a run and its diff. The diff is passed in because
/// reading it needs the worktree, which is `lib.rs`'s business.
pub fn proof(
    automation: &AutomationRecord,
    run: &AutomationRunRecord,
    diff: Option<&stack::StackDiff>,
) -> AutomationProof {
    let checks: Vec<ProofCheck> = run
        .gate
        .as_ref()
        .map(|gate| {
            gate.checks
                .iter()
                .map(|check| ProofCheck {
                    name: check.name.clone(),
                    command: check.command.clone(),
                    status: check.status.clone(),
                    summary: check.summary.clone(),
                    duration_ms: check.duration_ms,
                    output_tail: check.output_tail.clone(),
                    evidence_path: check.output_path.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    let files: Vec<ProofFile> = diff
        .map(|diff| {
            diff.files
                .iter()
                .map(|file| ProofFile {
                    path: file.path.clone(),
                    additions: file.additions,
                    deletions: file.deletions,
                })
                .collect()
        })
        .unwrap_or_default();
    let verdict = match run.status {
        AutomationRunStatus::Passed => "Verification passed.".to_string(),
        AutomationRunStatus::Approved => "Verification passed and the changes were merged.".to_string(),
        AutomationRunStatus::AwaitingApproval => match run.gate.as_ref() {
            Some(_) => "Verification passed. The changes await approval.".to_string(),
            None => "No gate is configured, so these changes are unverified. Review them yourself before approving.".to_string(),
        },
        AutomationRunStatus::Discarded => "The changes were discarded after review.".to_string(),
        AutomationRunStatus::Failed => run
            .failure_reason
            .clone()
            .unwrap_or_else(|| "The run failed.".to_string()),
        AutomationRunStatus::Cancelled => "The run was cancelled.".to_string(),
        AutomationRunStatus::Skipped => "The precheck reported nothing to do.".to_string(),
        _ => "The run has not finished.".to_string(),
    };
    AutomationProof {
        run_id: run.id.clone(),
        automation_name: automation.name.clone(),
        status: run.status,
        verdict,
        attempts: run.attempt,
        max_attempts: run.max_attempts,
        duration_ms: run.duration_ms(),
        started_at: run.started_at,
        trigger: run.trigger.clone(),
        checks,
        files_changed: files.len() as u32,
        files,
        agent_summary: run.agent_summary.clone(),
        cost_usd: run.cost_usd,
        base_commit: run.base_commit.clone(),
        branch: run.branch.clone(),
        timeline: run.timeline.clone(),
    }
}

#[cfg(test)]
mod tests;
