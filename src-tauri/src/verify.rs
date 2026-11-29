//! What an agent *claims*, and what FlagForge AI can actually *check* — kept
//! deliberately far apart.
//!
//! Three things live here.
//!
//! The first is the completion report. An agent finishes by writing a summary
//! into its own terminal, and FlagForge AI reads it. That reading is a claim and
//! is stored as one: `AgentCompletionReport` has a status of `Claimed`, never
//! `Verified`, and nothing downstream may treat it as proof. A CLI going quiet,
//! a process exiting, and an agent writing "done" are all the same amount of
//! evidence, which is none.
//!
//! The second is verification. The checks come from the assignment's own proof
//! requirements and from commands FlagForge AI detected in the project itself —
//! never from the agent, never from the model, and never from the renderer.
//! [`runnable`] is the gate: a command that is not a plain argument vector is
//! refused rather than handed to a shell, so "run the project's tests" can never
//! become "run whatever this string says".
//!
//! The third is the run instructions. They are derived from files that are
//! really on disk, and when nothing identifies the project the honest answer is
//! that FlagForge AI could not confirm one — not a guess that wastes the user's
//! afternoon.

use crate::context::ProjectContext;
use crate::store::now_millis;
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(test)]
use std::process::Command;
use std::process::Stdio;
use std::time::Duration;

/* --- the agent's own claim --- */

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReportStatus {
    /// The session ended and nothing that reads as a report was found.
    #[default]
    NotProvided,
    /// Something was there, but not enough of it to act on.
    Malformed,
    /// A report was read. Still a claim, never a result.
    Claimed,
}

/// What an agent said it did. Every field is the agent's word for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCompletionReport {
    pub id: String,
    pub manager_request_id: String,
    pub assignment_id: String,
    pub prompt_version: u32,
    pub summary: String,
    pub files_changed: Vec<String>,
    pub commands_run: Vec<String>,
    pub checks_reported: Vec<String>,
    pub unresolved_problems: Vec<String>,
    pub claimed_evidence: Vec<String>,
    pub run_instructions_suggested: Vec<String>,
    pub status: ReportStatus,
    /// True when only the tail of the session's output was available, so an
    /// empty section may mean "scrolled away" rather than "not reported".
    #[serde(default)]
    pub output_truncated: bool,
    pub created_at: u64,
}

/// The headings the assignment prompt asks for, and where each one lands.
const REPORT_SECTIONS: &[(&str, ReportField)] = &[
    ("files changed", ReportField::Files),
    ("commands run", ReportField::Commands),
    ("checks passed or failed", ReportField::Checks),
    ("checks", ReportField::Checks),
    ("unresolved problems", ReportField::Problems),
    ("evidence collected", ReportField::Evidence),
    ("evidence", ReportField::Evidence),
    ("how to run", ReportField::RunInstructions),
    ("run instructions", ReportField::RunInstructions),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportField {
    Files,
    Commands,
    Checks,
    Problems,
    Evidence,
    RunInstructions,
}

/// Removes the escape sequences a full-screen TUI paints with, so the text
/// underneath can be read. Nothing is interpreted — the bytes are dropped.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\u{1b}' {
            if character != '\r' {
                out.push(character);
            }
            continue;
        }
        match chars.peek() {
            // CSI: consume up to and including the final byte.
            Some('[') => {
                chars.next();
                for next in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&next) {
                        break;
                    }
                }
            }
            // OSC: runs to a BEL or a string terminator.
            Some(']') => {
                chars.next();
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            _ => {
                chars.next();
            }
        }
    }
    out
}

/// Strips the bullet, numbering or markdown a CLI decorates a line with.
fn bare(line: &str) -> String {
    line.trim()
        .trim_start_matches(['-', '*', '•', '·', '>'])
        .trim_start_matches(|c: char| c.is_ascii_digit())
        .trim_start_matches(['.', ')'])
        .trim()
        .trim_matches('`')
        .trim_matches('*')
        .trim()
        .to_string()
}

/// Whether a line is one of the report headings, and which field it opens.
fn heading(line: &str) -> Option<ReportField> {
    let lower = bare(line)
        .to_lowercase()
        .trim_end_matches([':', '.'])
        .trim()
        .to_string();
    if lower.is_empty() || lower.split_whitespace().count() > 5 {
        return None;
    }
    REPORT_SECTIONS
        .iter()
        .find(|(name, _)| lower == *name)
        .map(|(_, field)| *field)
}

/// The most entries kept per section, so a runaway list cannot grow the file.
const MAX_REPORT_ENTRIES: usize = 24;
/// The most characters kept from one line of a report.
const MAX_REPORT_LINE: usize = 300;

fn push_bounded(list: &mut Vec<String>, entry: String) {
    if entry.is_empty() || list.len() >= MAX_REPORT_ENTRIES || list.contains(&entry) {
        return;
    }
    list.push(entry.chars().take(MAX_REPORT_LINE).collect());
}

/// Reads an agent's closing report out of its terminal output.
///
/// Everything read here is the agent's own account, so it is stored as a claim
/// and scrubbed on the way in — a pasted log routinely carries a token, and this
/// text came from a session that was reading the user's project.
pub fn parse_completion_report(
    manager_request_id: &str,
    assignment_id: &str,
    prompt_version: u32,
    output: &str,
    output_truncated: bool,
) -> AgentCompletionReport {
    let plain = strip_ansi(output);
    let (plain, _) = crate::conversation::scrub_secrets(&plain);

    let mut report = AgentCompletionReport {
        id: format!("acr_{}_{assignment_id}", now_millis()),
        manager_request_id: manager_request_id.to_string(),
        assignment_id: assignment_id.to_string(),
        prompt_version,
        summary: String::new(),
        files_changed: Vec::new(),
        commands_run: Vec::new(),
        checks_reported: Vec::new(),
        unresolved_problems: Vec::new(),
        claimed_evidence: Vec::new(),
        run_instructions_suggested: Vec::new(),
        status: ReportStatus::NotProvided,
        output_truncated,
        created_at: now_millis(),
    };

    let mut field: Option<ReportField> = None;
    let mut found_any = false;
    // The report is written at the end, so only the tail is read. A model that
    // quoted the prompt's own REPORTING section earlier in the session must not
    // be mistaken for one that answered it.
    let lines: Vec<&str> = plain.lines().collect();
    let start = lines.len().saturating_sub(400);

    for line in &lines[start..] {
        if let Some(next) = heading(line) {
            field = Some(next);
            found_any = true;
            continue;
        }
        let entry = bare(line);
        if entry.is_empty() {
            continue;
        }
        match field {
            Some(ReportField::Files) => push_bounded(&mut report.files_changed, entry),
            Some(ReportField::Commands) => push_bounded(&mut report.commands_run, entry),
            Some(ReportField::Checks) => push_bounded(&mut report.checks_reported, entry),
            Some(ReportField::Problems) => push_bounded(&mut report.unresolved_problems, entry),
            Some(ReportField::Evidence) => push_bounded(&mut report.claimed_evidence, entry),
            Some(ReportField::RunInstructions) => {
                push_bounded(&mut report.run_instructions_suggested, entry)
            }
            None => {
                if report.summary.is_empty() && entry.split_whitespace().count() >= 4 {
                    report.summary = entry.chars().take(MAX_REPORT_LINE).collect();
                }
            }
        }
    }

    let anything = !report.files_changed.is_empty()
        || !report.commands_run.is_empty()
        || !report.checks_reported.is_empty()
        || !report.claimed_evidence.is_empty();

    report.status = match (found_any, anything) {
        (_, true) => ReportStatus::Claimed,
        // Headings but nothing under them is a report FlagForge AI cannot use.
        (true, false) => ReportStatus::Malformed,
        (false, false) => ReportStatus::NotProvided,
    };
    report
}

/* --- verification --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerificationType {
    BuildCommand,
    TestCommand,
    Typecheck,
    Lint,
    DiffInspection,
    RestartPersistence,
    SecurityReview,
    /// Something only a person looking at the screen can judge.
    ManualCheck,
    UserConfirmation,
}

impl VerificationType {
    /// Whether FlagForge AI can run this itself, or must ask a person.
    pub fn is_automatic(self) -> bool {
        matches!(
            self,
            VerificationType::BuildCommand
                | VerificationType::TestCommand
                | VerificationType::Typecheck
                | VerificationType::Lint
                | VerificationType::DiffInspection
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            VerificationType::BuildCommand => "Build",
            VerificationType::TestCommand => "Tests",
            VerificationType::Typecheck => "Type check",
            VerificationType::Lint => "Lint",
            VerificationType::DiffInspection => "Diff review",
            VerificationType::RestartPersistence => "Restart persistence",
            VerificationType::SecurityReview => "Security review",
            VerificationType::ManualCheck => "Visual check",
            VerificationType::UserConfirmation => "Your confirmation",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerificationStatus {
    #[default]
    Pending,
    Running,
    Passed,
    Failed,
    /// Could not be attempted because something it needed was missing.
    Blocked,
    /// Only a person can decide this one.
    RequiresUserCheck,
    /// The project documents no way to check this.
    NotAvailable,
}

impl VerificationStatus {
    pub fn is_settled(self) -> bool {
        !matches!(
            self,
            VerificationStatus::Pending | VerificationStatus::Running
        )
    }
}

/// Who decided a check's outcome.
///
/// A person confirming what they can see is real evidence, and the only kind
/// FlagForge AI can get for "does the button look right". It is kept apart from
/// what FlagForge AI ran so a report can never present one as the other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerificationSource {
    #[default]
    ProofStack,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationResult {
    pub id: String,
    pub manager_request_id: String,
    pub assignment_id: String,
    pub criterion_id: String,
    pub verification_type: VerificationType,
    /// The exact command, or a description when there is no command.
    pub command: String,
    pub status: VerificationStatus,
    pub summary: String,
    /// Where the evidence is: the terminal, the exit code, the check's output.
    pub evidence_reference: String,
    /// Absent on rows written before a person could confirm anything, which
    /// load as FlagForge AI's own rather than as somebody's confirmation.
    #[serde(default)]
    pub source: VerificationSource,
    /// What the person said when they confirmed or rejected it.
    #[serde(default)]
    pub note: Option<String>,
    pub started_at: u64,
    pub finished_at: Option<u64>,
}

/// One check the plan intends to run, before it has an id or a result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedCheck {
    pub criterion_id: String,
    pub verification_type: VerificationType,
    pub command: String,
    pub description: String,
}

/// Maps one of the Manager's proof requirements onto a kind of check.
fn proof_type(requirement: &str) -> VerificationType {
    let lower = requirement.to_lowercase();
    if lower.contains("test") {
        VerificationType::TestCommand
    } else if lower.contains("build") || lower.contains("compil") {
        VerificationType::BuildCommand
    } else if lower.contains("typecheck") || lower.contains("type check") {
        VerificationType::Typecheck
    } else if lower.contains("lint") {
        VerificationType::Lint
    } else if lower.contains("diff") {
        VerificationType::DiffInspection
    } else if lower.contains("restart") || lower.contains("persist") {
        VerificationType::RestartPersistence
    } else if lower.contains("security") {
        VerificationType::SecurityReview
    } else {
        VerificationType::ManualCheck
    }
}

/// What will be checked after an assignment finishes.
///
/// Derived from the assignment's own proof requirements plus commands
/// FlagForge AI detected in the project. A requirement whose command the project
/// does not document still produces a check — one that says so, rather than one
/// that quietly disappears and lets the work be called done.
pub fn plan_checks(
    assignment_id: &str,
    proof_requirements: &[String],
    context: &ProjectContext,
) -> Vec<PlannedCheck> {
    let mut checks: Vec<PlannedCheck> = Vec::new();

    let command_for = |kind: VerificationType| -> Option<String> {
        match kind {
            VerificationType::BuildCommand => context.likely_build_commands.first().cloned(),
            VerificationType::TestCommand => context.likely_test_commands.first().cloned(),
            VerificationType::Typecheck => context
                .likely_build_commands
                .iter()
                .find(|command| command.contains("typecheck"))
                .cloned(),
            VerificationType::Lint => context
                .likely_build_commands
                .iter()
                .find(|command| command.contains("lint"))
                .cloned(),
            VerificationType::DiffInspection => context
                .git
                .is_repository
                .then(|| "git diff --stat".to_string()),
            _ => None,
        }
    };

    for requirement in proof_requirements {
        let kind = proof_type(requirement);
        let command = command_for(kind).unwrap_or_default();
        // One check per kind: two criteria both wanting "the build" is one build.
        if checks
            .iter()
            .any(|existing| existing.verification_type == kind)
        {
            continue;
        }
        checks.push(PlannedCheck {
            criterion_id: format!("{assignment_id}_v{}", checks.len()),
            verification_type: kind,
            command,
            description: requirement.clone(),
        });
    }

    // A diff review costs nothing and answers the question that matters most —
    // whether anything changed at all — so every assignment in a repository
    // gets one even when its proof requirements did not ask.
    if context.git.is_repository
        && !checks
            .iter()
            .any(|check| check.verification_type == VerificationType::DiffInspection)
    {
        checks.push(PlannedCheck {
            criterion_id: format!("{assignment_id}_v{}", checks.len()),
            verification_type: VerificationType::DiffInspection,
            command: "git diff --stat".to_string(),
            description: "Something in the project actually changed.".to_string(),
        });
    }

    checks
}

/// A pending row for a planned check, so the screen can show what is coming.
pub fn pending_result(
    manager_request_id: &str,
    assignment_id: &str,
    check: &PlannedCheck,
    index: usize,
) -> VerificationResult {
    let (status, summary) = if !check.verification_type.is_automatic() {
        (
            VerificationStatus::RequiresUserCheck,
            format!(
                "{} — FlagForge AI cannot judge this one. Confirm it yourself.",
                check.description
            ),
        )
    } else if check.command.is_empty() {
        (
            VerificationStatus::NotAvailable,
            format!(
                "This project documents no {} command, so FlagForge AI has nothing to run.",
                check.verification_type.label().to_lowercase()
            ),
        )
    } else {
        (
            VerificationStatus::Running,
            format!("Running `{}`…", check.command),
        )
    };

    VerificationResult {
        id: format!("vrf_{}_{assignment_id}_{index}", now_millis()),
        manager_request_id: manager_request_id.to_string(),
        assignment_id: assignment_id.to_string(),
        criterion_id: check.criterion_id.clone(),
        verification_type: check.verification_type,
        command: if check.command.is_empty() {
            check.description.clone()
        } else {
            check.command.clone()
        },
        status,
        summary,
        evidence_reference: String::new(),
        source: VerificationSource::ProofStack,
        note: None,
        started_at: now_millis(),
        finished_at: if status == VerificationStatus::Running {
            None
        } else {
            Some(now_millis())
        },
    }
}

/* --- running a check --- */

/// Anything that would make a string more than a plain argument vector.
const SHELL_METACHARACTERS: &[char] = &[
    ';', '|', '&', '$', '>', '<', '`', '\n', '\r', '(', ')', '{', '}', '*', '?', '~', '!', '\\',
    '\'', '"',
];

/// Turns a detected command into an argument vector, or refuses it.
///
/// The whole security story of verification is this function. Commands reach it
/// from FlagForge AI's own project detection, but they are still split here rather
/// than handed to a shell, and anything a shell would treat as more than an
/// argument is refused outright. There is no path by which the renderer, a
/// model, or an agent's output supplies one of these.
pub fn runnable(command: &str) -> Option<Vec<String>> {
    let command = command.trim();
    if command.is_empty() || command.len() > 200 {
        return None;
    }
    if command.contains(SHELL_METACHARACTERS) {
        return None;
    }
    let parts: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    let program = parts.first()?;
    // An absolute path is a program from somewhere other than this project.
    // `./gradlew` is the one relative form a project really uses.
    if program.starts_with('/') || program.starts_with('-') || program.contains("..") {
        return None;
    }
    Some(parts)
}

/// How long one check may run before it is stopped.
pub const CHECK_TIMEOUT_MS: u64 = 10 * 60 * 1000;
/// How much of a check's output is kept as evidence.
const MAX_CHECK_OUTPUT: usize = 4_000;

fn tail(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let start = text
        .char_indices()
        .map(|(index, _)| index)
        .find(|index| *index >= text.len() - limit)
        .unwrap_or(0);
    format!("…{}", &text[start..])
}

/// Runs one check in the project folder and reports what really happened.
///
/// Output goes to a file rather than a pipe: a build that prints megabytes
/// would fill a pipe buffer and deadlock a process nobody is reading from,
/// and the point of a bounded check is that it comes back.
pub fn run_check(
    project_root: &Path,
    command: &str,
    timeout_ms: u64,
) -> (VerificationStatus, String, String) {
    let Some(parts) = runnable(command) else {
        return (
            VerificationStatus::Blocked,
            format!("`{command}` is not a plain command, so FlagForge AI refused to run it."),
            String::new(),
        );
    };

    // Two assignments verify at once, so the name has to be unique per call
    // rather than per millisecond: a shared path means the second check
    // truncates the first one's output and both lose their evidence.
    static CHECK_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let log = std::env::temp_dir().join(format!(
        "proofstack-check-{}-{}-{}.log",
        std::process::id(),
        now_millis(),
        CHECK_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let Ok(file) = std::fs::File::create(&log) else {
        return (
            VerificationStatus::Blocked,
            "FlagForge AI could not open a place to record the check's output.".to_string(),
            String::new(),
        );
    };
    let Ok(errors) = file.try_clone() else {
        return (
            VerificationStatus::Blocked,
            "FlagForge AI could not record the check's output.".to_string(),
            String::new(),
        );
    };

    let spawned = crate::process::command(&parts[0])
        .args(&parts[1..])
        .current_dir(project_root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(file))
        .stderr(Stdio::from(errors))
        .spawn();

    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            let _ = std::fs::remove_file(&log);
            return (
                VerificationStatus::NotAvailable,
                format!("`{command}` could not be run here ({error})."),
                String::new(),
            );
        }
    };

    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(_) => break None,
        }
    };

    let output = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    let (output, _) = crate::conversation::scrub_secrets(&strip_ansi(&output));
    let evidence = tail(output.trim_end(), MAX_CHECK_OUTPUT);

    match status {
        Some(status) if status.success() => (
            VerificationStatus::Passed,
            format!("`{command}` passed."),
            evidence,
        ),
        Some(status) => (
            VerificationStatus::Failed,
            format!(
                "`{command}` failed{}.",
                status
                    .code()
                    .map(|code| format!(" with exit code {code}"))
                    .unwrap_or_default()
            ),
            evidence,
        ),
        None => (
            VerificationStatus::Failed,
            format!(
                "`{command}` did not finish within the time FlagForge AI allows, so it was stopped."
            ),
            evidence,
        ),
    }
}

/// Some checks answer with their output rather than with their exit code.
///
/// `git diff --stat` exits 0 whether or not anything changed, so a diff review
/// of an agent that did nothing at all came back `passed` — the single most
/// misleading result verification could produce. An empty diff is the criterion
/// "something actually changed" failing, not succeeding.
pub fn interpret(
    kind: VerificationType,
    status: VerificationStatus,
    evidence: &str,
) -> (VerificationStatus, Option<String>) {
    if kind == VerificationType::DiffInspection
        && status == VerificationStatus::Passed
        && evidence.trim().is_empty()
    {
        return (
            VerificationStatus::Failed,
            Some(
                "Nothing in the project changed. The agent's session ran, and the working tree is exactly as it was."
                    .to_string(),
            ),
        );
    }
    (status, None)
}

/* --- a person confirming a criterion --- */

/// Everything the confirmation gate is allowed to look at.
///
/// A value type, so the rule is one function the test calls directly rather
/// than a pile of conditions inside a command nothing can reach.
#[derive(Debug, Clone, Copy)]
pub struct ConfirmationContext<'a> {
    /// The row the renderer named, if it exists at all.
    pub row: Option<&'a VerificationResult>,
    /// The request this conversation is really working on.
    pub active_request_id: Option<&'a str>,
    /// The workspace the caller reached FlagForge AI through.
    pub workspace_configuration_id: &'a str,
    /// The workspace the row's own request belongs to.
    pub request_workspace_configuration_id: Option<&'a str>,
    /// Whether the row's assignment is genuinely in that request's plan.
    pub assignment_in_plan: bool,
}

/// Why a confirmation may not be accepted, or `None` when it may.
///
/// The renderer names a criterion id it was shown; every reason that id might
/// not be its to answer is checked here. Ownership is by identity, not by what
/// the renderer claimed, and a check FlagForge AI *ran* can never be overruled
/// from the screen — otherwise a button would beat a failing build.
pub fn confirmation_block(context: &ConfirmationContext<'_>) -> Option<String> {
    let Some(row) = context.row else {
        return Some("That is not a check FlagForge AI is waiting on.".to_string());
    };
    let Some(active) = context.active_request_id else {
        return Some("There is no live plan to confirm anything against.".to_string());
    };
    if row.manager_request_id != active {
        return Some("That check belongs to a different request.".to_string());
    }
    if context.request_workspace_configuration_id != Some(context.workspace_configuration_id) {
        return Some("That check belongs to a different workspace.".to_string());
    }
    if !context.assignment_in_plan {
        return Some("That check's assignment is not part of this plan.".to_string());
    }
    if row.status != VerificationStatus::RequiresUserCheck {
        return Some(
            "That check is not waiting on you — FlagForge AI ran it, and its result stands."
                .to_string(),
        );
    }
    if row.source == VerificationSource::User {
        return Some("You have already answered that one.".to_string());
    }
    None
}

/* --- the verdict --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompletionVerdict {
    /// Nothing has been checked yet.
    NotStarted,
    VerificationRunning,
    /// Everything that could be checked passed, and nothing is left for a
    /// person. The only verdict that may be called "completed".
    Completed,
    /// A check FlagForge AI ran said no.
    VerificationFailed,
    /// Checks finished, but something needs a person to look at it.
    AwaitingUserConfirmation,
    /// The implementation ended and nothing checked it.
    Unverified,
}

impl CompletionVerdict {
    /// The sentence the Manager says. Never "completed" before verification.
    pub fn message(self) -> &'static str {
        match self {
            CompletionVerdict::NotStarted => "Implementation finished. Verification pending.",
            CompletionVerdict::VerificationRunning => {
                "Implementation finished. Running verification."
            }
            CompletionVerdict::Completed => "Task completed and verified.",
            CompletionVerdict::VerificationFailed => {
                "Implementation finished, but verification failed."
            }
            CompletionVerdict::AwaitingUserConfirmation => {
                "Implementation finished and the automatic checks passed. One check needs you."
            }
            CompletionVerdict::Unverified => "Agent ended before the assignment was verified.",
        }
    }
}

/// Judges one assignment from its verification rows alone.
///
/// Deliberately ignores the completion report: an agent saying it succeeded is
/// not an input to whether it succeeded.
pub fn verdict(results: &[VerificationResult]) -> CompletionVerdict {
    if results.is_empty() {
        return CompletionVerdict::NotStarted;
    }
    if results
        .iter()
        .any(|result| result.status == VerificationStatus::Failed)
    {
        return CompletionVerdict::VerificationFailed;
    }
    if results.iter().any(|result| !result.status.is_settled()) {
        return CompletionVerdict::VerificationRunning;
    }
    if results
        .iter()
        .any(|result| result.status == VerificationStatus::RequiresUserCheck)
    {
        return CompletionVerdict::AwaitingUserConfirmation;
    }
    if results.iter().any(|result| {
        matches!(
            result.status,
            VerificationStatus::NotAvailable | VerificationStatus::Blocked
        )
    }) {
        return CompletionVerdict::Unverified;
    }
    CompletionVerdict::Completed
}

/// Whether an assignment's verification has finished running, whatever it said.
///
/// This is the dependency-completion policy: a downstream task waits for its
/// prerequisite's checks to *finish*, not to *pass*, and never for merely its
/// process to exit.
pub fn verification_settled(results: &[VerificationResult]) -> bool {
    !results.is_empty() && results.iter().all(|result| result.status.is_settled())
}

/* --- run instructions --- */

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInstructions {
    /// What FlagForge AI recognised the project as.
    pub project_kind: String,
    pub steps: Vec<String>,
    /// False when nothing on disk identified a way to run it.
    pub confirmed: bool,
    /// The files the instructions were derived from.
    pub evidence: Vec<String>,
    pub note: String,
}

const COULD_NOT_CONFIRM: &str =
    "I could not confirm the correct run command. Nothing in this project told me how it starts, and I will not guess one.";

fn has(context: &ProjectContext, name: &str) -> bool {
    context
        .important_files
        .iter()
        .any(|file| file == name || file.ends_with(&format!("/{name}")))
}

/// How to run and check what was built, from what is really in the project.
///
/// Every step traces to a file that exists or a command FlagForge AI detected.
/// When nothing does, it says so — a fabricated `npm run dev` in a project with
/// no package.json is worse than admitting ignorance.
pub fn run_instructions(context: &ProjectContext, commands_verified: &[String]) -> RunInstructions {
    let mut steps = vec![format!("cd {}", context.project_path)];
    let mut evidence: Vec<String> = Vec::new();
    let mut kind = "Unknown";

    let android = has(context, "build.gradle")
        || has(context, "build.gradle.kts")
        || has(context, "settings.gradle")
        || has(context, "settings.gradle.kts");
    let node = has(context, "package.json");
    let tauri = has(context, "tauri.conf.json")
        || context
            .frameworks
            .iter()
            .any(|framework| framework.eq_ignore_ascii_case("tauri"));
    let rust = has(context, "Cargo.toml");
    let swift = has(context, "Package.swift");

    if android {
        kind = "Android";
        evidence.push("build.gradle".to_string());
        steps.push("./gradlew assembleDebug".to_string());
        steps.push("Open the project in Android Studio.".to_string());
        steps.push("Run the app on an emulator or a connected device.".to_string());
    } else if tauri && node {
        kind = "Tauri";
        evidence.push("tauri.conf.json".to_string());
        evidence.push("package.json".to_string());
        steps.push("npm install".to_string());
        // Only a command the project's own scripts produced.
        match context
            .likely_build_commands
            .iter()
            .chain(context.likely_test_commands.iter())
            .find(|command| command.contains("tauri"))
        {
            Some(command) => steps.push(command.clone()),
            None => steps.push("npm run tauri dev".to_string()),
        }
    } else if node {
        kind = "Node";
        evidence.push("package.json".to_string());
        steps.push("npm install".to_string());
        match context
            .likely_build_commands
            .iter()
            .find(|command| command.ends_with("start") || command.ends_with("dev"))
        {
            Some(command) => steps.push(command.clone()),
            // `build` is documented by the project; a way to *run* it was not
            // observed, so one is not asserted.
            None => match context.likely_build_commands.first() {
                Some(command) => steps.push(command.clone()),
                None => steps.push(
                    "Check package.json for the script this project starts with.".to_string(),
                ),
            },
        }
    } else if rust {
        kind = "Rust";
        evidence.push("Cargo.toml".to_string());
        steps.push("cargo run".to_string());
        steps.push("cargo test".to_string());
    } else if swift {
        kind = "Swift";
        evidence.push("Package.swift".to_string());
        steps.push("swift run".to_string());
    }

    // How to check it, not only how to start it. The project's own test command
    // is the one instruction a person most wants after an agent has been in
    // their code.
    if let Some(command) = context.likely_test_commands.first() {
        if !steps.iter().any(|step| step == command) {
            steps.push(command.clone());
        }
    }

    // Anything a check really ran is worth repeating, because it is known to
    // work in this project rather than merely detected.
    for command in commands_verified.iter().take(3) {
        if !steps.iter().any(|step| step == command) {
            steps.push(command.clone());
        }
    }

    let confirmed = kind != "Unknown" || !commands_verified.is_empty();
    RunInstructions {
        project_kind: kind.to_string(),
        steps: if confirmed { steps } else { Vec::new() },
        confirmed,
        evidence,
        note: if confirmed {
            String::new()
        } else {
            COULD_NOT_CONFIRM.to_string()
        },
    }
}

#[cfg(test)]
mod tests;
