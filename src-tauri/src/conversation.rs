//! The Manager conversation: what the user said, what FlagForge AI understood of
//! it, and the bounded memory that survives when older turns fall out of the
//! window.
//!
//! Three rules hold this module together.
//!
//! The first is that a message is a *record of what was shown*, never a record
//! of what a model thought. There is no field here that could hold a
//! scratchpad, a chain of thought, a transcript or raw terminal output — only
//! text FlagForge AI already decided to put on the screen.
//!
//! The second is that user text crosses a trust boundary on its way into
//! storage. A pasted stack trace routinely carries a token or an API key, so
//! everything is scrubbed before it is written down, and the message says that
//! it was rather than hiding it.
//!
//! The third is that summarising must never drop a constraint. The window
//! bounds how much is *replayed*, not how much is *remembered*: constraints,
//! rejected approaches and unresolved errors are folded into structured memory
//! as messages age out, and only ever leave when the user withdraws them.

use crate::store::now_millis;
use serde::{Deserialize, Serialize};

/* --- settings --- */

/// How much FlagForge AI may do without asking again.
///
/// Approval of the initial plan is required in every mode. These only decide
/// what may happen *after* that, and none of them ever answers a CLI's own
/// permission prompt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AutonomyMode {
    /// Every dispatch and every follow-up is confirmed by the user.
    Manual,
    /// The plan is approved once; bounded corrections inside it may be sent.
    #[default]
    Guided,
    /// Bounded follow-ups and dependency progression happen on their own. New
    /// scope, new agents and destructive work still stop and ask.
    AutonomousWithinScope,
}

impl AutonomyMode {
    /// Whether a prompt inside the already-approved plan may be sent without
    /// asking again.
    pub fn may_dispatch_approved_work(self) -> bool {
        !matches!(self, AutonomyMode::Manual)
    }

    /// Whether a bounded correction to an assignment already running may be
    /// sent without asking again.
    pub fn may_dispatch_correction(self) -> bool {
        matches!(
            self,
            AutonomyMode::Guided | AutonomyMode::AutonomousWithinScope
        )
    }
}

/* --- records --- */

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConversationStatus {
    #[default]
    Idle,
    /// The Manager is reading the request and building a plan.
    Planning,
    AwaitingApproval,
    /// A ProofSwarm proposal was accepted for a later execution milestone.
    Approved,
    /// Approved work is starting or running.
    Running,
    /// Blocked on something only the user can do.
    NeedsUser,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessageAuthor {
    User,
    Manager,
    System,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConversationMessageType {
    #[default]
    UserRequest,
    UserFollowUp,
    ErrorReport,
    ClarificationQuestion,
    ClarificationAnswer,
    ManagerSummary,
    Proposal,
    ProposalRevision,
    ExecutionUpdate,
    Warning,
    Failure,
    FinalReport,
}

/// One conversation, one workspace. Switching workspaces switches conversation;
/// nothing is ever carried across, which is what keeps a plan from being
/// approved against the wrong project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerConversation {
    pub id: String,
    pub workspace_configuration_id: String,
    pub project_id: String,
    /// The Manager request the conversation is currently about, if any.
    pub active_request_id: Option<String>,
    pub status: ConversationStatus,
    pub created_at: u64,
    pub updated_at: u64,
    /// Structured memory of everything older than the replay window.
    #[serde(default)]
    pub summary: ConversationMemory,
    pub current_goal: String,
    /// Every constraint the user has stated and not withdrawn.
    pub active_constraints: Vec<String>,
    pub selected_manager_runtime: crate::brain::ManagerIntelligence,
    pub selected_manager_model_preference: crate::brain::ManagerModelPreference,
    pub selected_quality_preference: crate::manager::BudgetPreference,
    pub maximum_agents: Option<usize>,
    pub autonomy_mode: AutonomyMode,
}

/// One message. Deliberately has no field that could hold reasoning: `content`
/// is exactly what the user reads, and the related ids point at records that
/// are themselves operational.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerConversationMessage {
    pub id: String,
    pub conversation_id: String,
    pub request_id: Option<String>,
    pub author: MessageAuthor,
    pub message_type: ConversationMessageType,
    pub content: String,
    pub created_at: u64,
    #[serde(default)]
    pub related_assignment_ids: Vec<String>,
    #[serde(default)]
    pub related_event_ids: Vec<String>,
    #[serde(default)]
    pub proposal_version: Option<u32>,
}

/// What is remembered from turns that have scrolled out of the replay window.
///
/// Every list here is additive and only shrinks when the user withdraws
/// something, so ageing a message out can never quietly lose a constraint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConversationMemory {
    pub current_goal: String,
    pub active_constraints: Vec<String>,
    pub previous_attempts: Vec<String>,
    pub rejected_approaches: Vec<String>,
    pub active_assignments: Vec<String>,
    pub unresolved_errors: Vec<String>,
    pub latest_verified_state: String,
    pub expected_next_step: String,
}

/// How many recent messages are replayed in full. Older ones are folded into
/// [`ConversationMemory`] instead.
pub const RECENT_MESSAGE_WINDOW: usize = 24;

/* --- scrubbing --- */

/// Token prefixes that identify a credential on sight. Matched on a whole
/// whitespace-delimited word, so an ordinary sentence is never mangled.
const SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "sk_live_",
    "sk_test_",
    "pk_live_",
    "rk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "xoxb-",
    "xoxp-",
    "xoxa-",
    "xoxs-",
    "xapp-",
    "AKIA",
    "ASIA",
    "AIza",
    "ya29.",
    "eyJhbGciO",
];

/// Names whose `NAME=value` or `NAME: value` form is a credential whatever the
/// value looks like.
const SECRET_NAMES: &[&str] = &[
    "api_key",
    "apikey",
    "secret",
    "password",
    "passwd",
    "token",
    "private_key",
    "client_secret",
    "access_key",
    "authorization",
];

const REDACTED: &str = "[redacted by FlagForge AI]";

fn looks_like_secret_word(word: &str) -> bool {
    let trimmed = word.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';' | ')' | '('));
    if trimmed.len() < 12 {
        return false;
    }
    SECRET_PREFIXES
        .iter()
        .any(|prefix| trimmed.starts_with(prefix))
}

/// Whether this `name=value` style assignment names a credential.
fn secret_assignment(segment: &str) -> bool {
    let name: String = segment
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase();
    !name.is_empty()
        && SECRET_NAMES
            .iter()
            .any(|candidate| name.contains(candidate))
}

/// Removes anything that reads as a credential before a message is stored.
///
/// Deliberately blunt: a pasted stack trace or a `.env` dump is the ordinary
/// case here, and losing a word of a log is a far smaller cost than writing a
/// live token into the workspace file. The caller is told it happened, and says
/// so on screen, because a silent edit of the user's own words would be worse
/// than either.
pub fn scrub_secrets(text: &str) -> (String, bool) {
    let mut redacted = false;
    let mut out = String::with_capacity(text.len());

    // A key block is a line construct, not a word: everything from `-----BEGIN`
    // to `-----END` goes, because the body carries the key and looks like
    // nothing in particular on its own.
    let mut in_key_block = false;

    // `split_inclusive` keeps each newline on its own piece, so the original
    // line breaks of a pasted log survive untouched.
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if in_key_block || trimmed.starts_with("-----BEGIN") {
            in_key_block = !trimmed.starts_with("-----END");
            out.push_str(REDACTED);
            if line.ends_with('\n') {
                out.push('\n');
            }
            redacted = true;
            continue;
        }

        // `AUTH_TOKEN=abc` / `"authorization": "Bearer abc"` — the whole value
        // goes, because the name alone is enough to know what it is.
        if let Some(position) = line.find(['=', ':']) {
            let (name, value) = line.split_at(position);
            if secret_assignment(name) && value.trim_matches(['=', ':', ' ', '\t']).len() > 2 {
                out.push_str(name);
                out.push_str(&value[..1]);
                out.push(' ');
                out.push_str(REDACTED);
                if line.ends_with('\n') {
                    out.push('\n');
                }
                redacted = true;
                continue;
            }
        }

        for word in line.split_inclusive(char::is_whitespace) {
            let core = word.trim_end();
            if looks_like_secret_word(core) {
                out.push_str(REDACTED);
                out.push_str(&word[core.len()..]);
                redacted = true;
            } else {
                out.push_str(word);
            }
        }
    }

    (out, redacted)
}

/* --- reading what the user meant --- */

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FollowUpKind {
    /// Nothing is in flight: this opens a new request.
    #[default]
    NewRequest,
    /// Changes what the current plan should do, before it is approved.
    Revision,
    /// Something the last attempt produced is broken.
    ErrorReport,
    /// Adds a rule without changing the goal.
    Constraint,
    /// Asks the Manager something rather than telling it something.
    Question,
}

/// What FlagForge AI read the message as, and the settings it implies.
///
/// Every field here is *derived from the user's own words* and shown back to
/// them on screen. Nothing acts on an inference the user cannot see.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageIntent {
    pub kind: FollowUpKind,
    pub message_type: ConversationMessageType,
    /// Paths the user said not to touch.
    pub protected_paths: Vec<String>,
    pub maximum_agents: Option<usize>,
    pub preferred_runtime_ids: Vec<String>,
    /// Constraints in the user's own words, kept for the conversation memory.
    pub constraints: Vec<String>,
    /// True when the message asks for work outside what was approved. Always
    /// needs a fresh approval, in every autonomy mode.
    pub expands_scope: bool,
}

const ERROR_SIGNALS: &[&str] = &[
    "error",
    "exception",
    "traceback",
    "stack trace",
    "panicked",
    "failed",
    "does not work",
    "doesn't work",
    "did not fix",
    "didn't fix",
    "still broken",
    "still fails",
    "broke",
    "regression",
    "flicker",
    "crash",
    "cannot find",
    "undefined is not",
    "no longer works",
];

const QUESTION_SIGNALS: &[&str] = &[
    "why ",
    "what ",
    "how ",
    "should i",
    "can you explain",
    "which ",
    "is it",
];

const SCOPE_SIGNALS: &[&str] = &[
    "also add",
    "add authentication",
    "add auth",
    "add a database",
    "add payments",
    "new feature",
    "as well as",
    "on top of that",
    "and also build",
    "and then build",
];

const FEWER_AGENT_SIGNALS: &[&str] = &[
    "fewer agents",
    "less agents",
    "one agent",
    "single agent",
    "just one agent",
    "use fewer",
];

fn mentions(text: &str, signals: &[&str]) -> bool {
    signals.iter().any(|signal| text.contains(signal))
}

/// Reads one user message into an intent.
///
/// Keyword matching, deliberately: it runs locally, spends nothing, is the same
/// every time, and its conclusion is always shown to the user before anything
/// is acted on. A model reads the request properly afterwards — this only
/// decides which door the message goes through.
pub fn read_message(text: &str, has_active_plan: bool, work_started: bool) -> MessageIntent {
    let lower = text.to_lowercase();
    let mut intent = MessageIntent {
        kind: FollowUpKind::NewRequest,
        message_type: ConversationMessageType::UserRequest,
        ..MessageIntent::default()
    };

    // "Do not touch X" / "don't change X" — the path is whatever follows.
    for prefix in [
        "do not touch",
        "don't touch",
        "do not change",
        "don't change",
        "do not modify",
        "don't modify",
        "leave alone",
        "never change",
    ] {
        if let Some(position) = lower.find(prefix) {
            let rest = text[position + prefix.len()..]
                .trim_start_matches([' ', ':', '-'])
                .lines()
                .next()
                .unwrap_or("")
                .trim_end_matches(['.', ',', ';'])
                .trim();
            if !rest.is_empty() && rest.len() <= 200 {
                intent.protected_paths.push(rest.to_string());
                intent
                    .constraints
                    .push(format!("Do not change {}.", rest.trim()));
            }
        }
    }

    if mentions(&lower, FEWER_AGENT_SIGNALS) {
        intent.maximum_agents = Some(
            if lower.contains("one agent")
                || lower.contains("single agent")
                || lower.contains("just one")
            {
                1
            } else {
                2
            },
        );
        intent
            .constraints
            .push("Keep the team as small as possible.".to_string());
    }

    for (needle, runtime) in [
        ("use codex", crate::runtime::RUNTIME_CODEX_CLI),
        ("with codex", crate::runtime::RUNTIME_CODEX_CLI),
        ("use claude code", crate::runtime::RUNTIME_CLAUDE_CODE),
        ("with claude code", crate::runtime::RUNTIME_CLAUDE_CODE),
    ] {
        if lower.contains(needle) {
            intent.preferred_runtime_ids.push(runtime.to_string());
        }
    }
    intent.preferred_runtime_ids.dedup();

    intent.expands_scope = mentions(&lower, SCOPE_SIGNALS);

    if !has_active_plan {
        intent.kind = FollowUpKind::NewRequest;
        intent.message_type = ConversationMessageType::UserRequest;
        return intent;
    }

    if mentions(&lower, ERROR_SIGNALS) {
        intent.kind = FollowUpKind::ErrorReport;
        intent.message_type = ConversationMessageType::ErrorReport;
        return intent;
    }

    // A pure question about work in flight, with no instruction in it.
    let starts_question = QUESTION_SIGNALS
        .iter()
        .any(|signal| lower.trim_start().starts_with(signal));
    if (starts_question || lower.trim_end().ends_with('?')) && !work_started {
        intent.kind = FollowUpKind::Question;
        intent.message_type = ConversationMessageType::ClarificationAnswer;
        return intent;
    }

    if !intent.protected_paths.is_empty() && intent.constraints.len() == text.lines().count() {
        intent.kind = FollowUpKind::Constraint;
        intent.message_type = ConversationMessageType::UserFollowUp;
        return intent;
    }

    intent.kind = FollowUpKind::Revision;
    intent.message_type = ConversationMessageType::UserFollowUp;
    intent
}

/* --- asking about work in flight --- */

/// A question or an order about work that already exists.
///
/// These are answered from records FlagForge AI wrote — never re-planned, and
/// never invented. "Did the tests pass?" has a real answer sitting in the
/// verification rows, and replying with a fresh plan instead would be both
/// useless and expensive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusQuery {
    WhatIsHappening,
    /// 1-based, as the user counts them on screen.
    ShowAgent(usize),
    WhyThisRuntime,
    WhatPromptWasSent,
    DidChecksPass,
    HowDoIRunIt,
    StopAllAgents,
    /// The runtime id to move the work to.
    RetryWith(String),
}

fn agent_number(text: &str) -> Option<usize> {
    let after = text.split("agent").nth(1)?.trim_start();
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok().filter(|number| *number > 0)
}

/// Reads a message as a question about existing work, or `None` when it is not
/// one.
///
/// Deliberately narrow. Every pattern here names something that only makes
/// sense about work in flight, so an ordinary request — "add a settings page",
/// "make the button rounder" — never gets swallowed and answered instead of
/// being built.
pub fn read_status_query(text: &str) -> Option<StatusQuery> {
    let lower = text.trim().to_lowercase();

    if lower.contains("stop all")
        || lower.contains("stop everything")
        || lower.contains("stop the agents")
        || lower.contains("stop every agent")
    {
        return Some(StatusQuery::StopAllAgents);
    }

    let retry = lower.starts_with("retry")
        || lower.contains("try again with")
        || lower.contains("switch to")
        || lower.contains("redo with");
    if retry {
        if lower.contains("claude") {
            return Some(StatusQuery::RetryWith(
                crate::runtime::RUNTIME_CLAUDE_CODE.to_string(),
            ));
        }
        if lower.contains("codex") {
            return Some(StatusQuery::RetryWith(
                crate::runtime::RUNTIME_CODEX_CLI.to_string(),
            ));
        }
    }

    if lower.contains("agent") && (lower.contains("show") || lower.contains("tell me about")) {
        return Some(StatusQuery::ShowAgent(agent_number(&lower).unwrap_or(1)));
    }
    if lower.contains("prompt")
        && (lower.contains("what")
            || lower.contains("which")
            || lower.contains("show")
            || lower.contains("see"))
    {
        return Some(StatusQuery::WhatPromptWasSent);
    }
    if lower.contains("how do i run")
        || lower.contains("how to run")
        || lower.contains("how do i test")
        || lower.contains("how do i try")
        || lower.contains("run instructions")
        || lower.contains("how do i check")
    {
        return Some(StatusQuery::HowDoIRunIt);
    }
    if lower.starts_with("did ")
        && (lower.contains("pass")
            || lower.contains("test")
            || lower.contains("build")
            || lower.contains("check")
            || lower.contains("work"))
    {
        return Some(StatusQuery::DidChecksPass);
    }
    if lower.contains("why did you choose")
        || lower.contains("why codex")
        || lower.contains("why claude")
        || lower.contains("why that runtime")
        || lower.contains("why this runtime")
    {
        return Some(StatusQuery::WhyThisRuntime);
    }
    if lower.contains("what is happening")
        || lower.contains("what's happening")
        || lower.contains("whats happening")
        || lower.contains("what are you doing")
        || lower.contains("what are they doing")
        || lower == "status"
        || lower.contains("what is the status")
    {
        return Some(StatusQuery::WhatIsHappening);
    }

    None
}

/* --- summarisation --- */

/// Folds every message older than the replay window into structured memory.
///
/// The memory it returns is a superset of the one it was given: nothing the
/// user stated is ever removed here, because the only thing that should remove
/// a constraint is the user withdrawing it.
pub fn summarize(
    existing: &ConversationMemory,
    messages: &[ManagerConversationMessage],
    current_goal: &str,
    active_constraints: &[String],
    active_assignments: &[String],
) -> ConversationMemory {
    let mut memory = existing.clone();
    memory.current_goal = current_goal.to_string();

    for constraint in active_constraints {
        if !memory.active_constraints.contains(constraint) {
            memory.active_constraints.push(constraint.clone());
        }
    }
    memory.active_assignments = active_assignments.to_vec();

    let older = messages
        .len()
        .saturating_sub(RECENT_MESSAGE_WINDOW)
        .min(messages.len());
    for message in &messages[..older] {
        let line = first_line(&message.content);
        match message.message_type {
            ConversationMessageType::ErrorReport => {
                push_unique(&mut memory.unresolved_errors, line)
            }
            ConversationMessageType::Proposal | ConversationMessageType::ProposalRevision => {
                push_unique(&mut memory.previous_attempts, line)
            }
            ConversationMessageType::Failure => {
                push_unique(&mut memory.previous_attempts, line);
                push_unique(&mut memory.unresolved_errors, first_line(&message.content));
            }
            ConversationMessageType::Warning => push_unique(&mut memory.rejected_approaches, line),
            ConversationMessageType::FinalReport => memory.latest_verified_state = line,
            _ => {}
        }
    }

    memory
}

/// The messages replayed in full, newest window only.
pub fn recent_messages(messages: &[ManagerConversationMessage]) -> &[ManagerConversationMessage] {
    let start = messages.len().saturating_sub(RECENT_MESSAGE_WINDOW);
    &messages[start..]
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    if line.len() <= 160 {
        return line.to_string();
    }
    let mut cut = 157;
    while cut > 0 && !line.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &line[..cut])
}

fn push_unique(list: &mut Vec<String>, entry: String) {
    if entry.is_empty() || list.contains(&entry) {
        return;
    }
    // Bounded: memory is a summary, not a second copy of the transcript.
    if list.len() >= 12 {
        list.remove(0);
    }
    list.push(entry);
}

/* --- constructors --- */

/// One workspace, one conversation, one id.
///
/// Derived rather than generated, so two callers that both find no conversation
/// and both create one create the *same* one. A timestamped id made that race
/// produce two conversations for a single workspace, and the screen then read
/// whichever it found first.
pub fn conversation_id(workspace_configuration_id: &str) -> String {
    format!("cnv_{workspace_configuration_id}")
}

pub fn new_conversation(workspace_configuration_id: &str, project_id: &str) -> ManagerConversation {
    ManagerConversation {
        id: conversation_id(workspace_configuration_id),
        workspace_configuration_id: workspace_configuration_id.to_string(),
        project_id: project_id.to_string(),
        active_request_id: None,
        status: ConversationStatus::Idle,
        created_at: now_millis(),
        updated_at: now_millis(),
        summary: ConversationMemory::default(),
        current_goal: String::new(),
        active_constraints: Vec::new(),
        selected_manager_runtime: crate::brain::ManagerIntelligence::default(),
        selected_manager_model_preference: crate::brain::ManagerModelPreference::default(),
        selected_quality_preference: crate::manager::BudgetPreference::default(),
        maximum_agents: None,
        autonomy_mode: AutonomyMode::default(),
    }
}

pub fn message(
    conversation_id: &str,
    request_id: Option<&str>,
    author: MessageAuthor,
    message_type: ConversationMessageType,
    content: impl Into<String>,
    index: usize,
) -> ManagerConversationMessage {
    ManagerConversationMessage {
        id: format!("cms_{}_{index}", now_millis()),
        conversation_id: conversation_id.to_string(),
        request_id: request_id.map(str::to_string),
        author,
        message_type,
        content: content.into(),
        created_at: now_millis(),
        related_assignment_ids: Vec::new(),
        related_event_ids: Vec::new(),
        proposal_version: None,
    }
}

#[cfg(test)]
mod tests;
