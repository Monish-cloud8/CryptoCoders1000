//! Getting an approved assignment from a plan to a working agent, without the
//! user touching a terminal.
//!
//! Two problems live here.
//!
//! The first is that a plan can need more terminals than a workspace has. The
//! old behaviour was to hand those assignments no terminal at all, which made
//! the plan unapprovable. So allocation reuses what is safe to reuse, creates
//! exactly the shortfall, and refuses honestly when the cap is reached — it
//! never repurposes a terminal somebody is using, and never quietly launches
//! half a plan.
//!
//! The second is why the prompt used to sit in the input box unsubmitted. A
//! coding-agent CLI is a full-screen TUI, and its composer treats a fast burst
//! of bytes containing newlines as multi-line text being typed. Every `\r` in
//! the prompt became another line in the box, including the last one, so the
//! prompt was written perfectly and never sent. The fix is the mechanism
//! terminals already have for exactly this: bracketed paste marks the block as
//! pasted content, and a separate carriage return afterwards is the keystroke
//! that submits it.

use crate::manager::{ManagerRole, ManagerTask, ManagerTaskGraph};
use crate::runtime::{RUNTIME_CLAUDE_CODE, RUNTIME_CODEX_CLI};
use crate::workspaces::{TerminalConfiguration, WorkspaceConfiguration};
use serde::{Deserialize, Serialize};

/* --- submission --- */

/// Bracketed paste. `ESC[200~` opens, `ESC[201~` closes.
///
/// Every terminal emulator FlagForge AI runs inside understands these, and every
/// TUI composer uses them to tell "the user pasted this" from "the user typed
/// this". Without them a 3 KB prompt is eighty separate Enter presses.
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// The keystroke that submits, sent on its own after the paste has closed.
const SUBMIT: &[u8] = b"\r";

/// One step of a submission, and how long to wait before the next one.
///
/// Separate writes rather than one buffer: the paste and the Enter are two
/// different events to the CLI, and sending them in a single write lets a
/// composer read the Enter as part of the pasted text — which is the bug.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmissionStep {
    pub bytes: Vec<u8>,
    /// Milliseconds to wait after this step before the next one.
    pub settle_ms: u64,
    pub label: &'static str,
}

/// The most bytes one PTY write may carry, leaving room for the markers.
///
/// A real assignment prompt runs past the single-write limit, and the old code
/// built one buffer and handed it over whole — so a long prompt was refused as
/// "too large for one message" and the assignment silently never went. A paste
/// is a stream, not a message: the bracket may be opened in one write and
/// closed several writes later, and the terminal joins them itself.
const MAX_STEP_BYTES: usize = crate::session::MAX_INPUT_BYTES - PASTE_START.len() - PASTE_END.len();

/// Splits at char boundaries so no write ends mid-character.
fn chunks(text: &str, limit: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > limit {
        let mut cut = limit;
        while cut > 0 && !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        if cut == 0 {
            break;
        }
        let (piece, tail) = rest.split_at(cut);
        pieces.push(piece);
        rest = tail;
    }
    if !rest.is_empty() || pieces.is_empty() {
        pieces.push(rest);
    }
    pieces
}

/// How a prompt is delivered to one runtime.
///
/// Both CLIs are TUIs and both take bracketed paste, so the sequence is the
/// same shape; what differs is how long each needs to finish redrawing before
/// the Enter lands. A CR that arrives mid-redraw is a CR the composer misses.
pub fn submission_steps(runtime_id: &str, prompt: &str) -> Vec<SubmissionStep> {
    let settle = match runtime_id {
        // Claude Code's composer re-renders the whole block on paste.
        RUNTIME_CLAUDE_CODE => 900,
        RUNTIME_CODEX_CLI => 700,
        _ => 900,
    };

    // A stray paste-end inside the prompt would close the bracket early and
    // turn the rest into keystrokes. It cannot occur in generated text, but the
    // prompt is editable, so it is removed rather than trusted.
    let body = strip_paste_markers(prompt);
    let pieces = chunks(&body, MAX_STEP_BYTES);
    let last = pieces.len() - 1;

    let mut steps: Vec<SubmissionStep> = pieces
        .iter()
        .enumerate()
        .map(|(index, piece)| {
            let mut bytes = Vec::with_capacity(piece.len() + PASTE_START.len() + PASTE_END.len());
            if index == 0 {
                bytes.extend_from_slice(PASTE_START);
            }
            bytes.extend_from_slice(piece.as_bytes());
            if index == last {
                bytes.extend_from_slice(PASTE_END);
            }
            SubmissionStep {
                bytes,
                // Only the final piece needs the composer to have finished
                // redrawing; the ones before it are just more pasted bytes.
                settle_ms: if index == last { settle } else { 40 },
                label: if index == last {
                    "prompt written"
                } else {
                    "prompt writing"
                },
            }
        })
        .collect();

    steps.push(SubmissionStep {
        bytes: SUBMIT.to_vec(),
        settle_ms: 0,
        label: "submitted",
    });
    steps
}

/// Removes anything that could close or reopen the paste bracket.
pub fn strip_paste_markers(prompt: &str) -> String {
    prompt.replace("\x1b[201~", "").replace("\x1b[200~", "")
}

/// How far one assignment's prompt got.
///
/// `SubmissionSent` and `SubmissionConfirmed` are deliberately different
/// things: FlagForge AI always knows it wrote the bytes, and only sometimes has
/// evidence the CLI accepted them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubmitStatus {
    #[default]
    NotStarted,
    WaitingForTerminal,
    WaitingForCli,
    WritingPrompt,
    PromptWritten,
    Submitting,
    /// The submit keystroke was written. Not a claim the CLI took it.
    SubmissionSent,
    /// The CLI produced fresh output after the submit. That is the evidence.
    SubmissionConfirmed,
    Failed,
    Cancelled,
}

/* --- allocation --- */

/// Why terminals may not be created for a plan, or `None` when they may.
///
/// Two callers, two different truths. Approval creates the panes a plan is
/// short of, and it does that while the request is still `Proposed` — so the
/// approving call has to be allowed exactly then. Every other caller comes
/// afterwards, when the plan really is approved.
///
/// Getting this wrong is not subtle: allocation refusing the approving call
/// meant approval always failed and nothing could ever start.
pub fn allocation_block(
    status: crate::manager::ManagerRequestStatus,
    approving: bool,
) -> Option<String> {
    use crate::manager::ManagerRequestStatus as Status;
    let allowed = if approving {
        // Only a plan a person is deciding on right now.
        status == Status::Proposed
    } else {
        matches!(
            status,
            Status::Approved | Status::Dispatching | Status::Running
        )
    };
    if allowed {
        None
    } else if approving {
        Some("This plan has already been decided.".to_string())
    } else {
        Some("This plan has not been approved yet.".to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AllocationType {
    ReusedExisting,
    CreatedNew,
    /// Nothing free and nothing may be created yet. Not a failure.
    WaitingForCapacity,
    /// Refused for a reason the user has to resolve.
    Blocked,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAllocationDecision {
    pub assignment_id: String,
    pub requested_runtime: String,
    pub selected_terminal_configuration_id: Option<String>,
    pub allocation_type: AllocationType,
    pub reuse_reason: Option<String>,
    pub creation_reason: Option<String>,
    /// What the terminal was doing before, when one was reused.
    pub previous_terminal_state: Option<String>,
    pub requires_new_terminal: bool,
    pub warnings: Vec<String>,
    /// The name a created terminal gets. Always the assignment's, never
    /// "Terminal 7".
    pub display_name: String,
}

/// What a terminal is doing, as far as allocation is concerned.
///
/// Anything that is not plainly free is not reused. "Unclear" is treated as
/// occupied on purpose: the cost of guessing wrong is typing a 3 KB prompt into
/// somebody's shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalState {
    Free,
    /// A live session FlagForge AI did not start for this request.
    Busy,
    /// Held by an assignment of this or another Manager request.
    OwnedByAssignment,
    /// The Manager Brain's own session. Never a worker.
    ManagerBrain,
    /// Waiting on a login or a permission prompt.
    NeedsAttention,
}

impl TerminalState {
    fn reusable(self) -> bool {
        self == TerminalState::Free
    }

    fn describe(self) -> &'static str {
        match self {
            TerminalState::Free => "idle",
            TerminalState::Busy => "running something else",
            TerminalState::OwnedByAssignment => "held by another assignment",
            TerminalState::ManagerBrain => "the Manager's own session",
            TerminalState::NeedsAttention => "waiting on you",
        }
    }
}

/// Everything allocation is allowed to look at. A value type, so the decision
/// is pure and can be tested without a workspace on disk.
#[derive(Debug, Clone)]
pub struct AllocationContext<'a> {
    pub configuration: &'a WorkspaceConfiguration,
    /// Per terminal id, what it is doing right now.
    pub terminal_states: &'a [(String, TerminalState)],
    /// Runtimes that are installed and signed in.
    pub ready_runtime_ids: &'a [String],
    /// Live sessions across the whole application, for the hard cap.
    pub live_sessions_total: usize,
    /// Live sessions in this workspace, for its independently configured cap.
    pub live_sessions_in_workspace: usize,
}

/// The name a worker terminal gets, from the assignment rather than a counter.
pub fn terminal_name(task: &ManagerTask, index: usize) -> String {
    let role = match task.role {
        ManagerRole::FrontendBuilder => "Frontend Builder",
        ManagerRole::BackendBuilder => "Backend Builder",
        ManagerRole::GeneralBuilder => "Builder",
        ManagerRole::Tester => "Tester",
        ManagerRole::Reviewer => "Reviewer",
        ManagerRole::SecurityReviewer => "Security Reviewer",
        ManagerRole::IntegrationAgent => "Integration",
        ManagerRole::Planner => "Planner",
        ManagerRole::Researcher => "Researcher",
        // A squad names its panes by handle rather than by task, so neither of
        // these reaches here today; they are spelled out so the enum stays
        // exhaustive rather than silently falling into a wildcard.
        ManagerRole::Coordinator => "Coordinator",
        ManagerRole::Scout => "Scout",
    };
    format!("Agent {} · {role}", index + 1)
}

/// What starting this plan would really do to the workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationPlan {
    pub decisions: Vec<TerminalAllocationDecision>,
    pub reused: usize,
    pub created: usize,
    pub blocked: usize,
    /// Existing terminals this plan does not touch.
    pub left_alone: usize,
    /// Sessions per runtime, so the approval summary can name them.
    pub by_runtime: Vec<(String, usize)>,
    /// Set when the plan does not fit. Nothing partial is started.
    pub capacity_problem: Option<String>,
}

/// Decides where every assignment will run.
///
/// Reuse first, because an idle pane the user already made is cheaper than a
/// new one. Then create, but only the shortfall and only within the caps. If
/// the whole plan does not fit, `capacity_problem` is set and the caller starts
/// nothing — a half-launched plan is worse than a refused one.
pub fn plan_allocations(
    graph: &ManagerTaskGraph,
    context: &AllocationContext<'_>,
) -> AllocationPlan {
    let mut plan = AllocationPlan::default();

    let state_of = |id: &str| -> TerminalState {
        context
            .terminal_states
            .iter()
            .find(|(candidate, _)| candidate == id)
            .map(|(_, state)| *state)
            .unwrap_or(TerminalState::Free)
    };

    // Terminals that could take a worker, in pane order.
    let mut free: Vec<&TerminalConfiguration> = context
        .configuration
        .terminals
        .iter()
        .filter(|terminal| state_of(&terminal.id).reusable())
        .collect();
    free.sort_by_key(|terminal| terminal.position);

    let mut configured = context.configuration.terminals.len();
    let mut global_live = context.live_sessions_total;
    let mut workspace_live = context.live_sessions_in_workspace;
    let workspace_ceiling = context
        .configuration
        .concurrency
        .maximum_concurrent_sessions as usize;
    let mut claimed: Vec<String> = Vec::new();

    for (index, task) in graph.tasks.iter().enumerate() {
        let runtime = task.routing.selected_runtime_id.clone();
        let mut decision = TerminalAllocationDecision {
            assignment_id: task.id.clone(),
            requested_runtime: runtime.clone(),
            selected_terminal_configuration_id: None,
            allocation_type: AllocationType::Blocked,
            reuse_reason: None,
            creation_reason: None,
            previous_terminal_state: None,
            requires_new_terminal: false,
            warnings: Vec::new(),
            display_name: terminal_name(task, index),
        };

        if !context.ready_runtime_ids.contains(&runtime) {
            decision.warnings.push(format!(
                "{runtime} is not installed or not signed in, so this assignment cannot start."
            ));
            plan.blocked += 1;
            plan.decisions.push(decision);
            continue;
        }

        // The pane the plan already picked, if it is still free.
        let already = task
            .assigned_terminal_configuration_id
            .as_deref()
            .filter(|id| !claimed.iter().any(|taken| taken == id))
            .and_then(|id| {
                context
                    .configuration
                    .terminals
                    .iter()
                    .find(|terminal| terminal.id == id)
            })
            .filter(|terminal| state_of(&terminal.id).reusable());

        // Otherwise the first free pane whose runtime already matches, then any
        // free pane — a pane with no session has nothing to disturb, so its
        // configured runtime is just a default to overwrite.
        let reusable = already.or_else(|| {
            free.iter()
                .find(|terminal| {
                    !claimed.iter().any(|taken| taken == &terminal.id)
                        && terminal.runtime_id.as_deref() == Some(runtime.as_str())
                })
                .or_else(|| {
                    free.iter()
                        .find(|terminal| !claimed.iter().any(|taken| taken == &terminal.id))
                })
                .copied()
        });

        let machine_maximum = crate::session::machine_session_capacity() as usize;
        let session_room = global_live < machine_maximum && workspace_live < workspace_ceiling;
        if reusable.is_some() && !session_room {
            decision.allocation_type = AllocationType::WaitingForCapacity;
            decision.warnings.push(
                if global_live >= machine_maximum {
                    format!(
                        "This computer is already running its maximum of {} sessions. Stop one before starting another.",
                        machine_maximum
                    )
                } else {
                    format!(
                        "Starting this would exceed the limit of {workspace_ceiling} sessions at once in this workspace."
                    )
                },
            );
            plan.blocked += 1;
            plan.decisions.push(decision);
            continue;
        }

        if let Some(terminal) = reusable {
            claimed.push(terminal.id.clone());
            global_live += 1;
            workspace_live += 1;
            decision.selected_terminal_configuration_id = Some(terminal.id.clone());
            decision.allocation_type = AllocationType::ReusedExisting;
            decision.previous_terminal_state = Some(TerminalState::Free.describe().to_string());
            decision.reuse_reason = Some(
                if terminal.runtime_id.as_deref() == Some(runtime.as_str()) {
                    format!(
                        "{} was idle and already set to this runtime.",
                        terminal.display_name
                    )
                } else {
                    format!(
                        "{} was idle, so it is being used for this assignment.",
                        terminal.display_name
                    )
                },
            );
            plan.reused += 1;
            plan.decisions.push(decision);
            continue;
        }

        // Nothing free: a new pane, if the caps allow one.
        decision.requires_new_terminal = true;
        let machine_maximum = crate::session::machine_session_capacity() as usize;
        let room = configured < crate::workspaces::max_terminals() as usize
            && workspace_live < workspace_ceiling
            && global_live < machine_maximum;

        if room {
            configured += 1;
            global_live += 1;
            workspace_live += 1;
            decision.allocation_type = AllocationType::CreatedNew;
            decision.creation_reason = Some(format!(
                "No idle terminal was free, so FlagForge AI is creating “{}” for this assignment.",
                decision.display_name
            ));
            plan.created += 1;
        } else {
            decision.allocation_type = AllocationType::WaitingForCapacity;
            decision.warnings.push(if configured >= crate::workspaces::max_terminals() as usize {
                format!("This workspace is at its limit of {} terminals, so no more can be opened here. Free one up, or start a second workspace.", crate::workspaces::max_terminals())
            } else if global_live >= machine_maximum {
                format!(
                    "This computer is already running its maximum of {} sessions. Stop one before starting another.",
                    machine_maximum
                )
            } else {
                format!("Starting this would exceed the limit of {workspace_ceiling} sessions at once in this workspace.")
            });
            plan.blocked += 1;
        }
        plan.decisions.push(decision);
    }

    plan.left_alone = context
        .configuration
        .terminals
        .iter()
        .filter(|terminal| !claimed.iter().any(|taken| taken == &terminal.id))
        .count();

    for decision in &plan.decisions {
        if matches!(
            decision.allocation_type,
            AllocationType::ReusedExisting | AllocationType::CreatedNew
        ) {
            match plan
                .by_runtime
                .iter_mut()
                .find(|(id, _)| id == &decision.requested_runtime)
            {
                Some((_, count)) => *count += 1,
                None => plan
                    .by_runtime
                    .push((decision.requested_runtime.clone(), 1)),
            }
        }
    }

    // One honest sentence rather than a partial launch.
    if plan.blocked > 0 {
        let short = plan.blocked;
        plan.capacity_problem = Some(format!(
            "{short} of {} assignment{} cannot be started right now. Reduce the team, or stop a session you no longer need — FlagForge AI will not stop one for you, and will not start half the plan.",
            graph.tasks.len(),
            if short == 1 { "" } else { "s" }
        ));
    }

    plan
}

#[cfg(test)]
mod tests;
