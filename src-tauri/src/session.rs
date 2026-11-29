//! PTY-backed runtime sessions: one real interactive CLI running inside a pane.
//!
//! This is the only place in FlagForge AI that starts a process, and the boundary
//! is deliberately narrow:
//!
//! * The renderer sends a **runtime id and a project id**. Never an executable
//!   path, never an argument list, never a working directory. Both ids are
//!   resolved through trusted sources — the runtime detector and the stored
//!   workspace — and everything else is derived in Rust.
//! * Native executables are spawned **directly**. Windows `.cmd` and `.bat`
//!   shims use the OS command interpreter with a fixed argv prefix because
//!   `CreateProcess` cannot execute batch files itself; no command string is
//!   assembled by FlagForge AI.
//! * The argument list comes only from the trusted provider manifest and stored
//!   settings. Each CLI still runs its own interactive interface; Auto mode is
//!   selected with that provider's documented arguments.
//! * The environment is an exhaustive allowlist of named variables. FlagForge AI
//!   adds the terminal identity the embedded xterm actually provides (`TERM`,
//!   `COLORTERM`, `TERM_PROGRAM`) so TUIs such as OpenCode can detect a capable
//!   terminal, and forwards no API key or token — neither its own nor one
//!   sitting in the surrounding shell. Each CLI authenticates through its own
//!   stored subscription login, which FlagForge AI never reads.
//! * Terminal bytes are streamed to the pane that owns the session and are
//!   never stored, logged, or written into the workspace.

use crate::credentials::{redact, CredentialStore, MacOsKeychainCredentialStore};
use crate::records::AgentRole;
use crate::runtime;
use crate::store::now_millis;
use portable_pty::{ChildKiller, CommandBuilder, NativePtySystem, PtySize, PtySystem};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const EVENT_OUTPUT: &str = "runtime-session-output";
pub const EVENT_STATUS: &str = "runtime-session-status";
pub const EVENT_EXITED: &str = "runtime-session-exited";

/// Largest single output event. A busy CLI is split across several rather than
/// sent as one unbounded payload.
const MAX_OUTPUT_CHUNK: usize = 8 * 1024;
/// Keep a continuously writing PTY from monopolizing its output pump while it
/// drains the reader channel. Full chunks are published inside this budget.
const MAX_OUTPUT_DRAIN_BYTES: usize = MAX_OUTPUT_CHUNK * 8;
/// The most bytes one dispatched PTY write may carry.
///
/// This is a *dispatch* chunk size, not a limit on what a person may send:
/// `execute::submission_steps` splits a prompt into writes this size and the
/// terminal joins them again. See `MAX_MESSAGE_BYTES` for what a keyboard —
/// or a clipboard — is allowed to put into one message.
pub const MAX_INPUT_BYTES: usize = 4 * 1024;
/// Largest single input message accepted from the renderer.
///
/// A keystroke is a few bytes and a paste is not, and for a long time both
/// were held to the dispatch chunk size above: pasting a prompt of any real
/// length was refused as "too large for one message", the renderer swallowed
/// the refusal, and the paste simply vanished. A paste is a stream — the
/// renderer splits anything longer than this and sends the pieces in order,
/// so this bounds one IPC message rather than bounding the clipboard.
pub const MAX_MESSAGE_BYTES: usize = 256 * 1024;
/// The most prompt text one dispatch may hold: one PTY write, less the newline
/// that submits it. A prompt past this cannot be sent, so it is refused while
/// the plan is still being checked rather than at the moment of sending.
pub const MAX_PROMPT_BYTES: usize = MAX_INPUT_BYTES - 1;
const READ_BUFFER: usize = 8 * 1024;
/// Burst of PTY reads are merged for this long before a renderer event.
///
/// Interactive CLIs redraw many small chunks per keystroke. Emitting each
/// one as its own Tauri event is what made typing in a pane feel laggy:
/// the webview spent the gap between keys deserialising and painting.
const OUTPUT_COALESCE_MS: u64 = 8;
/// Coalescing window while a session is streaming continuously.
///
/// An agent mid-turn redraws its TUI constantly. At 8 ms that is up to 125
/// IPC events a second per pane, and with several agents running the webview
/// spends its main thread decoding events instead of answering keystrokes.
/// Once a session has published recently it is streaming, so a longer window
/// costs nothing visible and cuts the event rate roughly threefold. A session
/// that has been quiet (someone typing at a prompt) keeps the short window.
const OUTPUT_STREAM_COALESCE_MS: u64 = 25;
/// A publish this recent means the session is streaming rather than echoing.
const OUTPUT_STREAMING_WINDOW_MS: u64 = 120;
/// The most output FlagForge AI will hold for a session that asked to be captured.
/// Only the Manager Brain asks; a worker's bytes are handed to its terminal and
/// forgotten, exactly as before.
/// Per-session bound shared by parser capture and terminal replay. At the hard
/// cap this retains at most four MiB for each purpose across live sessions.
const MAX_CAPTURE_BYTES: usize = 256 * 1024;
/// Finished sessions retained across the whole app. One newest session per pane
/// is normally enough; this global bound also covers deleted/renamed panes.
const MAX_FINISHED_SESSIONS: usize = 64;

/// Conservative fallback used before the native capacity estimate is available.
pub const MAX_CONCURRENT_SESSIONS: u32 = 16;

/// Resolves gateway credentials only when a process is really about to start.
/// Startup reads the encrypted vault only, so leftover per-provider items
/// cannot create a prompt storm; this is the one intentional migration path.
fn gateway_for_launch(runtime_id: &str) -> crate::agents::GatewayLaunchState {
    let state = crate::agents::gateway_launch_state(runtime_id);
    if state.configured && state.environment.is_empty() {
        if let Some(gateway) = crate::agents::gateway_override(runtime_id) {
            let secret = MacOsKeychainCredentialStore
                .read(&crate::agents::gateway_credential_id(runtime_id))
                .ok()
                .flatten();
            return crate::agents::resolve_gateway_launch(&gateway, secret);
        }
    }
    state
}

/// Estimates how many concurrent terminal processes this machine can reasonably
/// support. Each session gets a CPU and memory budget; this is deliberately a
/// capacity estimate rather than an unlimited process count.
pub fn machine_session_capacity() -> u32 {
    let cpus = std::thread::available_parallelism()
        .map(|value| value.get() as u32)
        .unwrap_or((MAX_CONCURRENT_SESSIONS / 2).max(1));
    let memory_gib = machine_memory_gib();
    let by_cpu = cpus.saturating_mul(2);
    let by_memory = memory_gib.saturating_sub(2).saturating_mul(2).max(2);
    by_cpu.max(1).min(by_memory.max(1))
}

#[cfg(target_os = "macos")]
fn machine_memory_gib() -> u32 {
    use std::process::Command;
    let output = Command::new("/usr/sbin/sysctl")
        .args(["-n", "hw.memsize"])
        .output();
    output
        .ok()
        .and_then(|value| String::from_utf8(value.stdout).ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|bytes| (bytes / (1024 * 1024 * 1024)) as u32)
        .unwrap_or(4)
}

#[cfg(not(target_os = "macos"))]
fn machine_memory_gib() -> u32 {
    4
}

const MIN_COLUMNS: u16 = 20;
const MAX_COLUMNS: u16 = 500;
const MIN_ROWS: u16 = 5;
const MAX_ROWS: u16 = 200;

/// How long a session gets to exit after a graceful request before it is killed.
/// Shared by every session being stopped together, so stopping sixteen panes
/// takes about as long as stopping one.
const GRACEFUL_STOP: Duration = Duration::from_millis(3_000);
/// The app is closing and the window is already gone: a shorter shared window.
const SHUTDOWN_GRACE: Duration = Duration::from_millis(600);
const STOP_POLL: Duration = Duration::from_millis(50);
/// A force-killed child should reap immediately. If it does not, retain its
/// live record and report the failed stop instead of orphaning it.
const FORCED_STOP_WAIT: Duration = Duration::from_millis(1_000);

/// The complete environment a session inherits. This list is exhaustive —
/// there is no pattern or prefix rule — so a variable reaches the child only by
/// being named here.
///
/// Deliberately absent: every credential-shaped variable, including
/// `ANTHROPIC_API_KEY`, `OPENAI_API_KEY` and `CLAUDE_CODE_OAUTH_TOKEN`.
/// FlagForge AI forwards no key of its own and no key from the surrounding shell.
/// Each CLI authenticates the way it always does, through its own stored
/// subscription login under `HOME`, which FlagForge AI never reads or copies.
const INHERITED_ENV: &[&str] = &[
    // Process execution and the terminal.
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "TZ",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "COLORTERM",
    // Config locations the CLIs honour.
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    // TLS and proxies, or the CLI cannot reach its own API.
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
];

/// Windows CLIs need the normal OS context that is not present in a POSIX
/// shell environment. These names contain no credentials: they locate the
/// user's profile, system DLLs, temporary directory and command interpreter.
/// Keep this list explicit so adding Windows support cannot widen the secret
/// boundary by accident.
#[cfg(any(windows, test))]
const WINDOWS_RUNTIME_ENV: &[&str] = &[
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "SystemRoot",
    "WINDIR",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "HOMEDRIVE",
    "HOMEPATH",
];

/// Terminal identity the embedded xterm actually provides. Finder-launched
/// apps have none of these, and OpenCode's TUI is unusable without truecolor.
const TERM_VALUE: &str = "xterm-256color";
const COLORTERM_VALUE: &str = "truecolor";
const TERM_PROGRAM_VALUE: &str = "ProofStack";
const LANG_FALLBACK: &str = "en_US.UTF-8";

/// `ETX` — what a terminal sends when Ctrl-C is pressed.
const INTERRUPT_BYTE: u8 = 0x03;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeSessionStatus {
    Preparing,
    WaitingForConfirmation,
    Starting,
    Running,
    Stopping,
    Stopped,
    /// The process ended by itself with a success exit code. This describes the
    /// process, never the work: the agent run stays `Ended`.
    Completed,
    Failed,
}

impl RuntimeSessionStatus {
    pub fn is_live(self) -> bool {
        matches!(
            self,
            Self::Preparing
                | Self::WaitingForConfirmation
                | Self::Starting
                | Self::Running
                | Self::Stopping
        )
    }

    fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped | Self::Completed | Self::Failed)
    }
}

/// One session. Holds no credential and no terminal output.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSessionRecord {
    pub id: String,
    pub project_id: String,
    pub task_id: Option<String>,
    pub agent_role: AgentRole,
    pub runtime_id: String,
    pub runtime_name: String,
    pub runtime_version: Option<String>,
    pub executable_path: String,
    /// Null for workspace-free Agent Mode; a path is present only for an
    /// explicitly selected Terminal/Project session.
    pub working_directory: Option<String>,
    pub status: RuntimeSessionStatus,
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    pub exit_code: Option<i32>,
    pub termination_reason: Option<String>,
    pub terminal_columns: u16,
    pub terminal_rows: u16,
    /// Reserved for manager-child sessions.
    pub parent_session_id: Option<String>,
    /// The workspace `AgentRunRecord` this session belongs to.
    pub agent_run_id: Option<String>,
    /// The saved workspace this session belongs to, when it was started from
    /// one. `None` for a session started outside a workspace configuration.
    #[serde(default)]
    pub workspace_configuration_id: Option<String>,
    /// The pane that owns this session. A pane finds its session through this
    /// rather than by searching the project for "the" running session.
    #[serde(default)]
    pub terminal_configuration_id: Option<String>,
    /// How the process is wired. A pane may hold one of each at once — its
    /// terminal and its chat are two surfaces of one unit — and the renderer
    /// tells them apart by this field.
    #[serde(default)]
    pub transport: SessionTransport,
}

/// Who a session belongs to. Carried on every event so a pane can drop anything
/// that is not its own without consulting shared state.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionOwner {
    pub session_id: String,
    pub project_id: String,
    pub workspace_configuration_id: Option<String>,
    pub terminal_configuration_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeOutputEvent {
    #[serde(flatten)]
    pub owner: SessionOwner,
    /// Strictly increasing per session. Nothing reads it yet — it is here so
    /// gap detection is possible without a protocol change, not because a gap
    /// is currently detected. Do not rely on it as a guarantee that is enforced.
    pub sequence: u64,
    pub data: String,
}

/// A bounded terminal snapshot used when an xterm subscribes after output has
/// already been emitted. `next_sequence` lets the renderer discard live events
/// already represented in the snapshot without losing events emitted during
/// the request.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeOutputReplay {
    pub data: String,
    pub truncated: bool,
    pub next_sequence: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeStatusEvent {
    #[serde(flatten)]
    pub owner: SessionOwner,
    pub status: RuntimeSessionStatus,
    pub timestamp: u64,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExitEvent {
    #[serde(flatten)]
    pub owner: SessionOwner,
    pub exit_code: Option<i32>,
    pub termination_reason: String,
    pub timestamp: u64,
}

/// How a session's process is wired to FlagForge AI.
///
/// `Pty` is every interactive terminal. `Pipes` exists for the chat view's
/// streaming-JSON sessions: Claude Code's `--print` mode refuses to wait for
/// streaming input when stdin is a TTY ("Input must be provided either through
/// stdin or as a prompt argument"), so those sessions get plain pipes. Same
/// lifecycle, same events, same bounded replay — only the file descriptors
/// differ, and resize becomes a no-op because there is no terminal to resize.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionTransport {
    #[default]
    Pty,
    Pipes,
}

/// Everything the caller chooses about a launch. The executable, arguments and
/// working directory are deliberately absent: those come only from [`LaunchPlan`].
#[derive(Debug, Clone)]
pub struct SessionRequest {
    pub task_id: Option<String>,
    pub agent_role: AgentRole,
    pub agent_run_id: Option<String>,
    pub workspace_configuration_id: Option<String>,
    pub terminal_configuration_id: Option<String>,
    pub transport: SessionTransport,
    pub columns: u16,
    pub rows: u16,
    /// How many sessions this workspace may hold at once. Checked against the
    /// live table before anything is spawned, and never above the hard cap.
    pub maximum_concurrent: u32,
    /// Keep a bounded copy of this session's output.
    ///
    /// False for every worker: their bytes go to their terminal and nowhere
    /// else. The Manager Brain sets it because one of the two CLIs answers on
    /// stdout rather than into a file, and that answer has to be readable.
    pub capture_output: bool,
    /// Whether anything may ever be written into this session's PTY.
    ///
    /// True for every terminal the user can type in. False for the Manager
    /// Brain, whose whole request rides on its command line — so there is
    /// nothing left to send it, and a bug that tried would be refused rather
    /// than typed into a planning session.
    pub accepts_input: bool,
    /// Agent Mode needs a private process cwd but must not expose it as a user
    /// workspace. Terminal and project sessions leave this true.
    pub expose_working_directory: bool,
    /// Variables added on top of the inherited allowlist. Only FlagForge AI's
    /// own namespace is accepted — `PROOFSTACK_*` keys, checked before the
    /// slot is reserved — so this cannot widen what a child inherits from the
    /// user's shell, only add what FlagForge AI itself allocated (a task's
    /// dev-server port).
    pub extra_environment: Vec<(String, String)>,
}

impl Default for SessionRequest {
    fn default() -> Self {
        Self {
            task_id: None,
            agent_role: AgentRole::Builder,
            agent_run_id: None,
            workspace_configuration_id: None,
            terminal_configuration_id: None,
            transport: SessionTransport::default(),
            columns: 80,
            rows: 24,
            maximum_concurrent: machine_session_capacity(),
            capture_output: false,
            accepts_input: true,
            expose_working_directory: true,
            extra_environment: Vec::new(),
        }
    }
}

/// What a validated launch resolved to. Built only in Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchPlan {
    pub project_id: String,
    pub runtime_id: String,
    pub runtime_name: String,
    pub runtime_version: Option<String>,
    pub executable: PathBuf,
    pub args: Vec<String>,
    /// The permission mode selected for this launch. Retained through process
    /// creation so providers that express Auto with an environment variable
    /// receive the same per-launch choice as providers that use CLI flags.
    pub auto_mode: bool,
    pub working_directory: PathBuf,
    /// Variable *names* a custom agent forwards from the user's own shell.
    /// Empty for every built-in CLI. Values are read at spawn and never stored.
    pub forward_environment: Vec<String>,
    /// `(variable, directory)` pointing the CLI at the active account's own
    /// config folder, or `None` to leave its default login alone.
    ///
    /// Built entirely in Rust from a stored account id — the renderer never
    /// names a path — which is why it bypasses `validated_extra_environment`,
    /// whose job is policing values that *did* come from outside.
    pub config_home: Option<(String, PathBuf)>,
    /// `(variable, value)` pairs pointing this CLI at a third-party gateway
    /// instead of its own API and login. Resolved in Rust from the stored
    /// override and the keychain, applied after the allowlist the same way
    /// `config_home` is — so a stale inherited value cannot win. Empty when
    /// the agent has no gateway configured.
    pub gateway_environment: Vec<(String, String)>,
    /// `(variable, value)` pairs carrying the secrets of every connected,
    /// enabled plugin this launch exposes. Resolved from the keychain at plan
    /// time, applied after the allowlist, and never written anywhere.
    pub plugin_environment: Vec<(String, String)>,
    /// The per-runtime MCP config file listing this launch's plugins. Holds
    /// only `${PROOFSTACK_PLUGIN_*}` references; the values live above.
    pub plugin_mcp_config: Option<PathBuf>,
}

/// Turns a failed readiness check into an action the user can take.
///
/// The login command is fixed by the runtime manifest, never supplied by the
/// renderer or copied from provider output. Keeping the generic prefix means
/// existing surfaces can still classify this as a launch refusal while the
/// pane gets the useful next step instead of the CLI's raw startup banner.
fn readiness_refusal(detection: &runtime::RuntimeDetection) -> String {
    if detection.readiness == runtime::RuntimeReadiness::AuthenticationRequired {
        let command = detection.login_command.trim();
        if !command.is_empty() {
            return format!(
                "{} is not ready to launch. Run `{command}` in a terminal, then refresh agents in Settings.",
                detection.display_name
            );
        }
    }
    format!(
        "{} is not ready to launch. Check it in Settings.",
        detection.display_name
    )
}

fn has_explicit_permission_mode(args: &[String]) -> bool {
    args.iter().any(|argument| {
        let argument = argument.to_ascii_lowercase();
        argument == "--permission-mode"
            || argument.starts_with("--permission-mode=")
            || argument.starts_with("--approval-")
    })
}

/// Resolves a launch from two ids and nothing else.
///
/// `canonical_project_path` comes from the stored workspace, and `detect` from
/// the runtime detector; both are re-checked here rather than trusted from the
/// last time they were looked at.
pub fn plan_launch(
    project_id: &str,
    canonical_project_path: Option<&str>,
    runtime_id: &str,
    detect: &dyn Fn(&str) -> Option<runtime::RuntimeDetection>,
    validate_path: &dyn Fn(&str) -> Result<PathBuf, String>,
    // `extra_args` is built by `crate::models::launch_flags` from a stored
    // decision, and is empty for every launch that is not a Manager assignment.
    extra_args: &[String],
    // A directory the user chose for one pane, saved on its terminal. `None`
    // means "the project (or its custom-agent subdirectory)", the historical
    // behavior. A named folder is re-validated here, at launch, because it may
    // have been moved or deleted since it was chosen.
    pane_working_directory: Option<&Path>,
) -> Result<LaunchPlan, String> {
    plan_launch_inner(
        project_id,
        canonical_project_path,
        runtime_id,
        detect,
        validate_path,
        extra_args,
        pane_working_directory,
        crate::agents::auto_permissions(),
        false,
    )
}

/// Plans a swarm launch with the provider Auto mode explicitly chosen for this run.
/// The only additional arguments come from the built-in provider manifest.
#[allow(clippy::too_many_arguments)]
pub fn plan_swarm_launch_with_auto_mode(
    project_id: &str,
    canonical_project_path: Option<&str>,
    runtime_id: &str,
    detect: &dyn Fn(&str) -> Option<runtime::RuntimeDetection>,
    validate_path: &dyn Fn(&str) -> Result<PathBuf, String>,
    extra_args: &[String],
    pane_working_directory: Option<&Path>,
    auto_mode_enabled: bool,
) -> Result<LaunchPlan, String> {
    plan_launch_inner(
        project_id,
        canonical_project_path,
        runtime_id,
        detect,
        validate_path,
        extra_args,
        pane_working_directory,
        auto_mode_enabled,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn plan_launch_inner(
    project_id: &str,
    canonical_project_path: Option<&str>,
    runtime_id: &str,
    detect: &dyn Fn(&str) -> Option<runtime::RuntimeDetection>,
    validate_path: &dyn Fn(&str) -> Result<PathBuf, String>,
    extra_args: &[String],
    pane_working_directory: Option<&Path>,
    auto_mode_enabled: bool,
    explicit_swarm_choice: bool,
) -> Result<LaunchPlan, String> {
    let Some(stored_path) = canonical_project_path else {
        return Err("That project is not in this workspace.".to_string());
    };

    // Revalidated now: the folder may have been moved, deleted or made
    // unreadable since it was opened.
    let project_directory = validate_path(stored_path)?;
    // Every agent runs inside the selected project. A pane may have been given
    // a directory of its own; a custom agent may name a subdirectory of it. A
    // pane's own choice comes first — the user made it after the agent's
    // default was set — and both are re-checked against the real folder here
    // rather than trusting the check that accepted them when they were stored.
    let working_directory = match pane_working_directory {
        Some(claimed) => pane_directory_inside(claimed, &project_directory)?,
        None => working_directory_for(runtime_id, &project_directory)?,
    };

    let Some(base) = runtime::launch_args(runtime_id) else {
        return Err(format!("`{runtime_id}` is not a supported runtime."));
    };
    // The base list is a manifest constant plus whatever the user configured
    // for this agent, both resolved in Rust. Anything after it comes from
    // `models::launch_flags` and never from the renderer.
    //
    // On shell-compatible platforms Claude Code gets one more: a `--settings`
    // that asks it for the usage the status bar shows. Scoped to this process,
    // never written to the user's own settings, and empty whenever anything
    // about it is not in place — see `usage::claude_launch_args`. Windows uses
    // a native command interpreter rather than the generated POSIX script, so
    // it deliberately launches without this optional flag.
    let capture = if runtime_id == crate::agents::AGENT_CLAUDE_CODE
        && crate::usage::claude_status_line_supported()
    {
        crate::usage::claude_launch_args().unwrap_or_default()
    } else {
        Vec::new()
    };
    // And the agent's own auto mode, when the launch choice allows it — so
    // panes open the way the operator selected, using the provider manifest's
    // flag. An agent whose vendor documents no auto mode contributes nothing.
    let auto = if has_explicit_permission_mode(&base) || has_explicit_permission_mode(extra_args) {
        Vec::new()
    } else if explicit_swarm_choice {
        crate::agents::explicit_auto_launch_args(runtime_id, auto_mode_enabled)
    } else {
        crate::agents::auto_launch_args_for_mode(runtime_id, auto_mode_enabled)
    };
    let args: Vec<String> = base
        .into_iter()
        .chain(capture)
        .chain(auto)
        .chain(extra_args.iter().cloned())
        .collect();

    // Authentication lives outside FlagForge AI and may change while the app is
    // open (for example, the user signs out in the provider CLI). The normal
    // detection list is cached for UI responsiveness, but a launch must never
    // trust that stale snapshot or let the CLI open on its own login error.
    runtime::invalidate_cache();
    let Some(detection) = detect(runtime_id) else {
        return Err(format!("`{runtime_id}` is not a supported runtime."));
    };

    // `Unverified` launches. It means the executable is there and runnable but
    // FlagForge AI could not confirm a sign-in state — usually because the CLI
    // documents no status command. Refusing would make ten of the twelve agents
    // unlaunchable over a question their own first screen answers.
    if !matches!(
        detection.readiness,
        runtime::RuntimeReadiness::Ready | runtime::RuntimeReadiness::Unverified
    ) {
        return Err(readiness_refusal(&detection));
    }

    let Some(executable) = detection.executable_path.as_deref().map(PathBuf::from) else {
        return Err(format!(
            "{} has no detected executable.",
            detection.display_name
        ));
    };

    if !runtime::verify_executable(&executable) {
        return Err(format!(
            "{} is no longer an executable file at its detected location.",
            detection.display_name
        ));
    }

    // A configured gateway replaces the CLI's own endpoint and login. The
    // launch environment was resolved at publish time from the stored override
    // and the keychain; an override whose key is missing refuses to launch
    // rather than running the CLI half-configured against a gateway it cannot
    // authenticate to.
    let gateway = gateway_for_launch(runtime_id);
    if gateway.configured && gateway.environment.is_empty() {
        return Err(format!(
            "{} is set to use a third-party gateway, but its API key is not saved. \
             Add the key in Settings → Agents.",
            detection.display_name
        ));
    }

    // Plugins come last: every connected service this agent is allowed to act
    // through, as one MCP config plus the secret values its references need.
    // An agent whose manifest claims no MCP support gets an empty result, and
    // a misconfigured plugin skips itself — neither may fail the launch.
    // Interactive Code panes skip OpenCode's schema-compat hook: that file
    // plugin is what made every OpenCode TUI launch hang or error.
    let plugin_launch = crate::plugins::terminal_launch_injection(runtime_id);
    let args = args
        .into_iter()
        .chain(plugin_launch.arguments.iter().cloned())
        .collect();

    Ok(LaunchPlan {
        project_id: project_id.to_string(),
        runtime_id: runtime_id.to_string(),
        runtime_name: detection.display_name,
        runtime_version: detection.version,
        executable,
        args,
        auto_mode: auto_mode_enabled,
        working_directory,
        forward_environment: forwarded_environment_for(runtime_id),
        // The active account's config directory, if this agent has one and its
        // CLI documents a variable that moves it. `None` for everything else,
        // which leaves the CLI's own default login exactly as it was.
        config_home: crate::accounts::active_config_home(runtime_id),
        gateway_environment: gateway.environment,
        plugin_environment: plugin_launch.environment,
        plugin_mcp_config: plugin_launch.mcp_config_path,
    })
}

/// Plans a workspace-free Agent Mode launch. The private directory is only an
/// execution anchor for CLIs that require `cwd`; it is never exposed as the
/// session cwd and is never a user project.
///
/// `structured` asks for native Agent chat: only a CLI that advertises
/// headless structured output and MCP may run that way. The false path is used
/// only for private prompt summaries, which drive a CLI through its own
/// interactive interface without exposing that process as Agent chat.
pub fn plan_agent_launch(
    runtime_id: &str,
    private_directory: &Path,
    extra_args: &[String],
    structured: bool,
) -> Result<LaunchPlan, String> {
    plan_agent_launch_with_plugins(runtime_id, private_directory, extra_args, structured, true)
}

/// Plans a provider process that can summarize one user prompt but must not
/// inherit the app's connected MCP tools. It accepts every detected, runnable
/// coding CLI, including custom and discovered CLIs; the caller chooses the
/// native or interactive transport.
pub fn plan_agent_summary_launch(
    runtime_id: &str,
    private_directory: &Path,
    extra_args: &[String],
) -> Result<LaunchPlan, String> {
    plan_agent_launch_with_plugins(runtime_id, private_directory, extra_args, false, false)
}

fn plan_agent_launch_with_plugins(
    runtime_id: &str,
    private_directory: &Path,
    extra_args: &[String],
    structured: bool,
    include_plugins: bool,
) -> Result<LaunchPlan, String> {
    if structured {
        let capable = crate::agents::manifest(runtime_id).is_some_and(|manifest| {
            manifest.capabilities.headless
                && manifest.capabilities.structured_output
                && manifest.capabilities.mcp
        });
        if !capable {
            return Err(
                "That runtime cannot provide FlagForge AI's native Agent chat. Choose a provider with a native chat adapter."
                    .to_string(),
            );
        }
    } else if crate::agents::manifest(runtime_id).is_none()
        && !runtime::is_discovered_runtime_id(runtime_id)
    {
        return Err(format!("`{runtime_id}` is not a supported runtime."));
    }
    let Some(base) = runtime::launch_args(runtime_id) else {
        return Err(format!("`{runtime_id}` is not a supported runtime."));
    };
    // Agent Mode has no workspace launcher around this plan, so it performs
    // the same fresh auth/readiness check here before starting a provider.
    runtime::invalidate_cache();
    let Some(detection) = runtime::detect_one(runtime_id) else {
        return Err(format!("`{runtime_id}` is not a supported runtime."));
    };
    if !matches!(
        detection.readiness,
        runtime::RuntimeReadiness::Ready | runtime::RuntimeReadiness::Unverified
    ) {
        return Err(readiness_refusal(&detection));
    }
    let Some(executable) = detection.executable_path.as_deref().map(PathBuf::from) else {
        return Err(format!(
            "{} has no detected executable.",
            detection.display_name
        ));
    };
    if !runtime::verify_executable(&executable) {
        return Err(format!(
            "{} is no longer an executable file at its detected location.",
            detection.display_name
        ));
    }
    let gateway = gateway_for_launch(runtime_id);
    if gateway.configured && gateway.environment.is_empty() {
        return Err(format!(
            "{} is set to use a third-party gateway, but its API key is not saved.",
            detection.display_name
        ));
    }
    // Plugins are app-wide for normal Agent Mode. A summary process is
    // deliberately isolated from them: the terminal bytes it receives are
    // untrusted, so they must not be able to reach a connected service.
    let plugin_launch = if include_plugins {
        crate::plugins::launch_injection(runtime_id)
    } else {
        crate::plugins::PluginLaunch::default()
    };
    if include_plugins && runtime_id == crate::agents::AGENT_KIMI_CLI {
        if let Some(source) = plugin_launch.mcp_config_path.as_deref() {
            let target_dir = private_directory.join(".kimi-code");
            let target = target_dir.join("mcp.json");
            if let Ok(config) = std::fs::read(source) {
                let _ = std::fs::create_dir_all(&target_dir);
                let _ = std::fs::write(target, config);
            }
        }
    }
    let args = base
        .into_iter()
        .chain(extra_args.iter().cloned())
        .chain(plugin_launch.arguments.iter().cloned())
        .collect();
    Ok(LaunchPlan {
        project_id: String::new(),
        runtime_id: runtime_id.to_string(),
        runtime_name: detection.display_name,
        runtime_version: detection.version,
        executable,
        args,
        auto_mode: crate::agents::auto_permissions(),
        working_directory: private_directory.to_path_buf(),
        forward_environment: forwarded_environment_for(runtime_id),
        config_home: crate::accounts::active_config_home(runtime_id),
        gateway_environment: gateway.environment,
        plugin_environment: plugin_launch.environment,
        plugin_mcp_config: plugin_launch.mcp_config_path,
    })
}

/// Where one agent runs. The project directory, unless a custom agent named a
/// subdirectory of it — and then only if that subdirectory really is inside.
///
/// The containment check is done on canonical paths, so a symlink pointing out
/// of the project is caught here even though it passed the textual check when
/// the override was stored.
fn working_directory_for(runtime_id: &str, project: &Path) -> Result<PathBuf, String> {
    let Some(user) = crate::agents::override_for(runtime_id) else {
        return Ok(project.to_path_buf());
    };
    let crate::agents::WorkingDirectoryMode::Subdirectory(relative) = &user.working_directory
    else {
        return Ok(project.to_path_buf());
    };

    let candidate = project.join(relative);
    let resolved = std::fs::canonicalize(&candidate)
        .map_err(|_| format!("`{relative}` is not a folder inside this project."))?;
    if !resolved.starts_with(project) || !resolved.is_dir() {
        return Err(format!("`{relative}` is not a folder inside this project."));
    }
    Ok(resolved)
}

/// Where a pane's own chosen directory is, if the user gave it one.
///
/// Re-validates what the user picked when the pane was set up: the folder may
/// have been moved, deleted or made unreadable since the pane was created, and
/// a stale path must refuse to launch rather than silently fall back to the
/// project root.
///
/// The containment check is done against the real project directory, on
/// canonical paths, so a symlink that escaped later cannot smuggle a session
/// outside the project.
fn pane_directory_inside(claimed: &Path, project: &Path) -> Result<PathBuf, String> {
    let resolved = std::fs::canonicalize(claimed)
        .map_err(|_| "The folder this terminal starts in no longer exists.".to_string())?;
    if !resolved.is_dir() {
        return Err("The folder this terminal starts in is no longer a directory.".to_string());
    }
    let canonical_project = std::fs::canonicalize(project)
        .map_err(|_| "The project folder no longer exists or cannot be reached.".to_string())?;
    if !resolved.starts_with(&canonical_project) {
        return Err("The folder this terminal starts in is not inside this project.".to_string());
    }
    Ok(resolved)
}

/// The variable *names* a custom agent forwards from the user's own shell.
///
/// Only a custom agent has any: a built-in CLI authenticates through its own
/// stored login and FlagForge AI puts no key near it, which is the invariant
/// [`INHERITED_ENV`] exists to hold. `agents::validate_override` is what makes
/// the list safe to read back; this only asks for it.
fn forwarded_environment_for(runtime_id: &str) -> Vec<String> {
    let is_custom = crate::agents::manifest(runtime_id)
        .is_some_and(|manifest| manifest.kind == crate::agents::AgentKind::Custom);
    if !is_custom {
        return Vec::new();
    }
    crate::agents::override_for(runtime_id)
        .map(|user| user.environment_names)
        .unwrap_or_default()
}

/// The environment the child gets: exactly the named allowlist, plus the
/// terminal identity the embedded xterm provides, plus any variable a *custom*
/// agent's owner asked for by name.
///
/// `forward` is empty for every built-in CLI, so the invariant above is
/// unchanged for them: no key of FlagForge AI's and none from the surrounding
/// shell. A custom agent is the user's own program, and naming the variables it
/// needs is the only way to run one — so the names are honoured, the values are
/// read here and nowhere else, and neither is ever written down.
fn child_environment(parent: &[(String, String)], forward: &[String]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = parent
        .iter()
        .filter(|(key, _)| {
            inherited_environment_key(key)
                || forward
                    .iter()
                    .any(|wanted| environment_key_matches(wanted, key))
        })
        .cloned()
        .collect();
    // Replaced rather than inherited: the parent is often a Finder-launched
    // app with no COLORTERM, or a host terminal whose TERM_PROGRAM would make
    // OpenCode feature-detect the wrong emulator.
    for key in ["TERM", "COLORTERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION"] {
        env.retain(|(existing, _)| !environment_key_matches(existing, key));
    }
    // A Finder-launched app does not load the user's shell profile. Add the
    // same trusted install directories used by runtime detection so a found
    // scripts installed outside the app bundle can resolve their runtime
    // interpreter inside the terminal too.
    if env
        .iter()
        .any(|(key, _)| environment_key_matches(key, "PATH"))
    {
        if let Some(path) = crate::agents::runtime_path() {
            env.retain(|(key, _)| !environment_key_matches(key, "PATH"));
            env.push(("PATH".to_string(), path));
        }
    }
    // Windows CLIs commonly use USERPROFILE rather than HOME. Supplying both
    // aliases keeps account/config discovery stable for Node-based shims while
    // still deriving the value from the already allowlisted OS context.
    #[cfg(windows)]
    if !env
        .iter()
        .any(|(key, _)| environment_key_matches(key, "HOME"))
    {
        if let Some((_, profile)) = env
            .iter()
            .find(|(key, _)| environment_key_matches(key, "USERPROFILE"))
        {
            env.push(("HOME".to_string(), profile.clone()));
        }
    }
    env.push(("TERM".to_string(), TERM_VALUE.to_string()));
    env.push(("COLORTERM".to_string(), COLORTERM_VALUE.to_string()));
    env.push(("TERM_PROGRAM".to_string(), TERM_PROGRAM_VALUE.to_string()));
    env.push((
        "TERM_PROGRAM_VERSION".to_string(),
        env!("CARGO_PKG_VERSION").to_string(),
    ));
    // OpenCode's TUI needs a UTF-8 locale. A Finder launch often has none.
    if !env.iter().any(|(key, _)| {
        environment_key_matches(key, "LANG")
            || environment_key_matches(key, "LC_ALL")
            || environment_key_matches(key, "LC_CTYPE")
    }) {
        env.push(("LANG".to_string(), LANG_FALLBACK.to_string()));
    }
    env
}

fn inherited_environment_key(key: &str) -> bool {
    if INHERITED_ENV
        .iter()
        .any(|allowed| environment_key_matches(key, allowed))
    {
        return true;
    }

    #[cfg(windows)]
    {
        WINDOWS_RUNTIME_ENV
            .iter()
            .any(|allowed| environment_key_matches(key, allowed))
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(any(windows, test))]
fn windows_environment_key_matches(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

#[cfg(windows)]
fn environment_key_matches(left: &str, right: &str) -> bool {
    windows_environment_key_matches(left, right)
}

#[cfg(not(windows))]
fn environment_key_matches(left: &str, right: &str) -> bool {
    left == right
}

/// The sanitized child environment built from the current process environment:
/// exactly the allowlist, plus the embedded terminal's identity. Session
/// spawns reach it through `child_environment`; OpenCode's per-turn chat runs
/// build it here.
pub fn sanitized_environment() -> Vec<(String, String)> {
    let parent: Vec<(String, String)> = std::env::vars().collect();
    child_environment(&parent, &[])
}

/// Refuses any extra variable outside FlagForge AI's own namespace. Only Rust
/// builds these values,
/// so a rejection is a bug being caught, not input being negotiated with.
fn validated_extra_environment(extra: &[(String, String)]) -> Result<(), String> {
    for (key, value) in extra {
        let named_ours = key.starts_with("PROOFSTACK_")
            && key
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_');
        if !named_ours || value.len() > 4096 || value.chars().any(char::is_control) {
            return Err(format!("`{key}` is not a variable FlagForge AI may set."));
        }
    }
    Ok(())
}

pub fn clamp_size(columns: u16, rows: u16) -> (u16, u16) {
    (
        columns.clamp(MIN_COLUMNS, MAX_COLUMNS),
        rows.clamp(MIN_ROWS, MAX_ROWS),
    )
}

/// Splits at the end of the last complete UTF-8 sequence. A character straddling
/// two reads is carried over rather than rendered as a replacement character.
fn split_complete_utf8(bytes: &[u8]) -> (&[u8], &[u8]) {
    let mut offset = 0;
    while offset < bytes.len() {
        match std::str::from_utf8(&bytes[offset..]) {
            Ok(_) => return (bytes, &[]),
            // The suffix after any earlier invalid bytes is incomplete. Keep
            // it for the next read; the complete prefix is decoded lossily.
            Err(error) if error.error_len().is_none() => {
                return bytes.split_at(offset + error.valid_up_to());
            }
            // Skip one genuinely invalid sequence and keep scanning. Looking
            // only at the first error loses a later valid character whose bytes
            // happen to straddle this read boundary.
            Err(error) => {
                offset += error.valid_up_to() + error.error_len().unwrap_or(1);
            }
        }
    }
    (bytes, &[])
}

/// Splits text into events no larger than `max`, always on a character boundary.
fn chunk_on_char_boundary(text: &str, max: usize) -> Vec<&str> {
    let mut chunks = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let mut end = max;
        while end > 0 && !rest.is_char_boundary(end) {
            end -= 1;
        }
        if end == 0 {
            break;
        }
        let (chunk, tail) = rest.split_at(end);
        chunks.push(chunk);
        rest = tail;
    }
    if !rest.is_empty() {
        chunks.push(rest);
    }
    chunks
}

/// One session's PTY handles, behind their own locks.
///
/// Deliberately *not* inside the session table: writing to a PTY whose child
/// has stopped reading blocks until the buffer drains, and doing that while
/// holding the table would stall every other pane's input, resize and status.
/// The table is locked only long enough to clone this `Arc`.
#[derive(Default)]
struct SessionIo {
    writer: Mutex<Option<Box<dyn Write + Send>>>,
    master: Mutex<Option<Box<dyn portable_pty::MasterPty + Send>>>,
    killer: Mutex<Option<Box<dyn ChildKiller + Send + Sync>>>,
}

impl SessionIo {
    /// Releases the PTY, which also unblocks any reader still sitting on it.
    fn release(&self) {
        if let Ok(mut writer) = self.writer.lock() {
            *writer = None;
        }
        if let Ok(mut master) = self.master.lock() {
            *master = None;
        }
    }
}

/// A session that has been asked to exit: its identity, its "fully finalized"
/// flag, and the handles needed to force it if the shared grace period runs
/// out. The flag is published only after `finish` has made the record terminal.
struct PendingStop {
    session_id: String,
    finalized: Arc<AtomicBool>,
    io: Arc<SessionIo>,
}

/// Anything the renderer can address. The process handles never leave Rust.
struct LiveSession {
    record: RuntimeSessionRecord,
    io: Arc<SessionIo>,
    process_id: Option<u32>,
    exited: Arc<AtomicBool>,
    /// False for the Manager Brain. Checked on every write.
    accepts_input: bool,
    /// A bounded copy of this session's output, when it asked for one.
    capture: Arc<OutputCapture>,
    /// Always-on bounded terminal replay, independent of parser capture.
    replay: Arc<OutputReplayBuffer>,
    /// When this session last produced output, and whether it has produced any
    /// at all. A CLI that has painted its interface and then gone quiet is the
    /// closest thing to a readiness signal either CLI gives us.
    activity: Arc<OutputActivity>,
}

#[derive(Default)]
struct OutputActivity {
    first_at: AtomicU64,
    last_at: AtomicU64,
}

/// A bounded copy of one session's output, kept only when the session asked for
/// it. Oldest bytes are dropped rather than growing without limit, and the
/// buffer is dropped with the session.
#[derive(Default)]
struct OutputCapture {
    enabled: AtomicBool,
    text: Mutex<String>,
    /// Number of Unicode scalar values currently retained in `text`.
    char_count: AtomicUsize,
    /// True once bytes were dropped, so a caller can refuse to parse a stream
    /// it only has the tail of rather than parsing half an answer.
    truncated: AtomicBool,
    /// How many characters have been dropped off the front, so a cursor into
    /// the stream can follow the buffer sliding rather than being reset.
    dropped: AtomicUsize,
}

impl OutputCapture {
    fn push(&self, chunk: &str) {
        if !self.enabled.load(Ordering::SeqCst) {
            return;
        }
        let Ok(mut text) = self.text.lock() else {
            return;
        };
        // Re-checked under the lock. A chunk that passed the check above can
        // otherwise arrive after capture was switched off and the buffer
        // cleared — putting the tail of a login or trust prompt back into a
        // buffer that was emptied precisely to keep it out.
        if !self.enabled.load(Ordering::SeqCst) {
            return;
        }
        text.push_str(chunk);
        let mut char_count = self.char_count.load(Ordering::SeqCst) + chunk.chars().count();
        if text.len() > MAX_CAPTURE_BYTES {
            let overflow = text.len() - MAX_CAPTURE_BYTES;
            // Split on a character boundary: a truncated buffer must still be
            // valid UTF-8 for anything downstream to look at it.
            let mut lost = 0;
            let cut = text
                .char_indices()
                .find_map(|(index, _)| {
                    if index >= overflow {
                        Some(index)
                    } else {
                        lost += 1;
                        None
                    }
                })
                .unwrap_or(text.len());
            text.drain(..cut);
            char_count = char_count.saturating_sub(lost);
            self.dropped.fetch_add(lost, Ordering::SeqCst);
            self.truncated.store(true, Ordering::SeqCst);
        }
        self.char_count.store(char_count, Ordering::SeqCst);
    }

    /// Returns only the portion after a persisted character cursor. An idle
    /// poll gets an empty string without cloning or scanning the retained
    /// buffer, which is the common case once a terminal has gone quiet.
    fn snapshot_from(&self, output_cursor: usize) -> Option<(String, bool, usize, usize)> {
        if !self.enabled.load(Ordering::SeqCst) {
            return None;
        }
        let text = self.text.lock().ok()?;
        let truncated = self.truncated.load(Ordering::SeqCst);
        let dropped = self.dropped.load(Ordering::SeqCst);
        let total_chars = self.char_count.load(Ordering::SeqCst);
        let cursor = output_cursor.saturating_sub(dropped).min(total_chars);
        let fresh = if cursor >= total_chars {
            String::new()
        } else if cursor == 0 {
            text.clone()
        } else {
            text.char_indices()
                .nth(cursor)
                .map(|(byte_index, _)| text[byte_index..].to_string())
                .unwrap_or_default()
        };
        Some((fresh, truncated, dropped, total_chars))
    }
}

/// Terminal scrollback retained independently of structured parser capture.
#[derive(Default)]
struct OutputReplayState {
    chunks: VecDeque<(u64, String)>,
    bytes: usize,
    first_chunk_trimmed: bool,
    truncated: bool,
    /// Sequence immediately after the newest retained chunk.
    next_sequence: u64,
}

/// Text and its reconciliation metadata are one atomic snapshot. Keeping these
/// in separate atomics let a subscriber clone text, then observe the sequence
/// of a later write and discard that later event as though it were replayed.
#[derive(Default)]
struct OutputReplayBuffer {
    state: Mutex<OutputReplayState>,
}

impl OutputReplayBuffer {
    fn push(&self, chunk: &str, next_sequence: u64) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.bytes += chunk.len();
        state
            .chunks
            .push_back((next_sequence.saturating_sub(1), chunk.to_owned()));
        // Bound both bytes and metadata when a process emits tiny chunks.
        while state.bytes > MAX_CAPTURE_BYTES || state.chunks.len() > 4096 {
            let overflow = state.bytes.saturating_sub(MAX_CAPTURE_BYTES);
            let front_len = state
                .chunks
                .front()
                .map(|(_, data)| data.len())
                .unwrap_or(0);
            if state.chunks.len() > 4096 || overflow >= front_len {
                state.chunks.pop_front();
                state.bytes -= front_len;
                state.first_chunk_trimmed = false;
            } else {
                let data = &mut state.chunks.front_mut().unwrap().1;
                let cut = data
                    .char_indices()
                    .map(|(index, _)| index)
                    .find(|index| *index >= overflow)
                    .unwrap_or(data.len());
                data.drain(..cut);
                state.bytes -= cut;
                state.first_chunk_trimmed = true;
            }
            state.truncated = true;
        }
        state.next_sequence = next_sequence;
    }

    fn snapshot(&self) -> Option<RuntimeOutputReplay> {
        self.snapshot_from(None)
    }

    fn snapshot_from(&self, from_sequence: Option<u64>) -> Option<RuntimeOutputReplay> {
        let state = self.state.lock().ok()?;
        let truncated = match from_sequence {
            None => state.truncated,
            Some(sequence) => state
                .chunks
                .front()
                .map(|(first, _)| {
                    sequence < *first || (sequence == *first && state.first_chunk_trimmed)
                })
                .unwrap_or(sequence < state.next_sequence),
        };
        Some(RuntimeOutputReplay {
            data: state
                .chunks
                .iter()
                .filter(|(sequence, _)| from_sequence.map_or(true, |from| *sequence >= from))
                .map(|(_, data)| data.as_str())
                .collect(),
            truncated,
            next_sequence: state.next_sequence,
        })
    }
}

impl OutputActivity {
    fn touch(&self) {
        let now = now_millis();
        let _ = self
            .first_at
            .compare_exchange(0, now, Ordering::SeqCst, Ordering::SeqCst);
        self.last_at.store(now, Ordering::SeqCst);
    }
}

impl LiveSession {
    fn owner(&self) -> SessionOwner {
        SessionOwner {
            session_id: self.record.id.clone(),
            project_id: self.record.project_id.clone(),
            workspace_configuration_id: self.record.workspace_configuration_id.clone(),
            terminal_configuration_id: self.record.terminal_configuration_id.clone(),
        }
    }
}

/// Every session FlagForge AI owns, keyed by session id.
///
/// There is no "active session" anywhere in this type: each pane addresses its
/// own session by id, and the only shared state is the table itself — held
/// briefly, and never across a spawn, a read, a write or a wait.
///
/// Stored in Tauri managed state rather than in a command's stack, so a handle
/// outlives the call that created it and shutdown can find every child.
#[derive(Default)]
pub struct SessionManager {
    sessions: Mutex<HashMap<String, LiveSession>>,
    counter: AtomicU64,
}

/// Emitting is injected so the lifecycle can be tested without a Tauri app.
pub trait SessionEvents: Send + Sync + 'static {
    fn output(&self, event: RuntimeOutputEvent);
    fn status(&self, event: RuntimeStatusEvent);
    fn exited(&self, event: RuntimeExitEvent);
}

impl SessionManager {
    fn next_id(&self) -> String {
        format!(
            "ses_{}_{}",
            now_millis(),
            self.counter.fetch_add(1, Ordering::SeqCst)
        )
    }

    fn prune_finished_locked(sessions: &mut HashMap<String, LiveSession>) {
        let mut finished: Vec<(String, u64)> = sessions
            .iter()
            .filter(|(_, session)| session.record.status.is_terminal())
            .map(|(id, session)| {
                (
                    id.clone(),
                    session
                        .record
                        .completed_at
                        .or(session.record.started_at)
                        .unwrap_or(0),
                )
            })
            .collect();
        if finished.len() <= MAX_FINISHED_SESSIONS {
            return;
        }
        finished.sort_by(|left, right| left.1.cmp(&right.1).then(left.0.cmp(&right.0)));
        let remove = finished.len() - MAX_FINISHED_SESSIONS;
        for (id, _) in finished.into_iter().take(remove) {
            sessions.remove(&id);
        }
    }

    fn prune_replaced_pane_session(&self, record: &RuntimeSessionRecord) {
        let (Some(workspace_id), Some(terminal_id)) = (
            record.workspace_configuration_id.as_deref(),
            record.terminal_configuration_id.as_deref(),
        ) else {
            return;
        };
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        sessions.retain(|id, session| {
            id == &record.id
                || session.record.workspace_configuration_id.as_deref() != Some(workspace_id)
                || session.record.terminal_configuration_id.as_deref() != Some(terminal_id)
                // `reserve` refuses a second live session for one pane, so a
                // live sibling should not exist here. Stating it locally rather
                // than inferring it from a caller elsewhere in the file: this
                // is the one removal path that could drop the only handle to a
                // running process, and every other one checks this.
                || session.record.status.is_live()
        });
    }

    /// Drops records and replay buffers after their workspace has been deleted.
    ///
    /// A live record is never dropped, for the same reason `forget_sessions`
    /// will not drop one: its handles are the only way the process can still be
    /// stopped. Deletion stops everything it can see first, but a pane-less
    /// Manager session can start after that snapshot — it is rolled back by its
    /// own launch path, which needs this record to still be here to do it.
    /// Returns how many records were dropped.
    pub fn forget_workspace_sessions(&self, workspace_configuration_id: &str) -> usize {
        let Ok(mut sessions) = self.sessions.lock() else {
            return 0;
        };
        let before = sessions.len();
        sessions.retain(|_, session| {
            session.record.workspace_configuration_id.as_deref() != Some(workspace_configuration_id)
                || !session.record.status.is_terminal()
        });
        before - sessions.len()
    }

    /// Drops exact pane-owned records after a caller has synchronously stopped
    /// them. Live records and pane-less Manager sessions are never removed,
    /// so a cleanup bug cannot orphan a process or erase parser output.
    pub fn forget_sessions(&self, session_ids: &[String]) -> usize {
        let Ok(mut sessions) = self.sessions.lock() else {
            return 0;
        };
        let before = sessions.len();
        sessions.retain(|id, session| {
            let requested = session_ids.iter().any(|candidate| candidate == id);
            let pane_owned = session.record.terminal_configuration_id.is_some();
            // Stopping is still live: its waiter has not confirmed a terminal
            // record yet, and forgetting it would orphan the process/handles.
            let stopped = session.record.status.is_terminal();
            !(requested && pane_owned && stopped)
        });
        before - sessions.len()
    }

    /// How many sessions are starting, running or stopping right now.
    pub fn live_count(&self) -> usize {
        self.sessions
            .lock()
            .map(|sessions| {
                sessions
                    .values()
                    // Pane units, not processes: a chat companion shares its
                    // pane's slot, so it is not a second session here.
                    .filter(|session| {
                        session.record.status.is_live()
                            && session.record.transport == SessionTransport::Pty
                    })
                    .count()
            })
            .unwrap_or(0)
    }

    /// Live sessions belonging to one saved workspace.
    pub fn live_in_workspace(&self, workspace_configuration_id: &str) -> Vec<RuntimeSessionRecord> {
        self.sessions
            .lock()
            .map(|sessions| {
                let mut records: Vec<RuntimeSessionRecord> = sessions
                    .values()
                    .filter(|session| {
                        session.record.status.is_live()
                            && session.record.workspace_configuration_id.as_deref()
                                == Some(workspace_configuration_id)
                            // A session with no pane belongs to no pane. Without
                            // this the Builder pane adopts the Manager Brain,
                            // renders its planning output, and offers a Stop
                            // button that would kill the plan being made.
                            && session.record.terminal_configuration_id.is_some()
                    })
                    .map(|session| session.record.clone())
                    .collect();
                records.sort_by(|a, b| a.id.cmp(&b.id));
                records
            })
            .unwrap_or_default()
    }

    /// The newest pane-owned session for every terminal in a workspace,
    /// including finished sessions whose bounded scrollback is still available.
    pub fn sessions_in_workspace(
        &self,
        workspace_configuration_id: &str,
    ) -> Vec<RuntimeSessionRecord> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut newest: HashMap<String, RuntimeSessionRecord> = HashMap::new();
        for session in sessions.values() {
            if session.record.workspace_configuration_id.as_deref()
                != Some(workspace_configuration_id)
            {
                continue;
            }
            let Some(terminal_id) = session.record.terminal_configuration_id.clone() else {
                continue;
            };
            let replace = newest.get(&terminal_id).is_none_or(|existing| {
                (
                    session.record.started_at.unwrap_or(0),
                    session.record.id.as_str(),
                ) > (existing.started_at.unwrap_or(0), existing.id.as_str())
            });
            if replace {
                newest.insert(terminal_id, session.record.clone());
            }
        }
        let mut records: Vec<_> = newest.into_values().collect();
        records.sort_by(|left, right| {
            left.terminal_configuration_id
                .cmp(&right.terminal_configuration_id)
        });
        records
    }

    /// Whether a session's CLI looks ready for typed input.
    ///
    /// A PTY reporting Running only means the process started; a CLI may still
    /// be painting its interface, showing a trust dialog or asking to sign in.
    /// The signal used here is that the session has produced output and then
    /// stayed quiet for `quiet_ms` — a real observation of the terminal rather
    /// than a fixed sleep. It is never the only gate: the user can always send
    /// the assignment themselves, and nothing is sent without one or the other.
    pub fn output_settled(&self, session_id: &str, quiet_ms: u64) -> bool {
        self.sessions
            .lock()
            .ok()
            .and_then(|sessions| {
                let session = sessions.get(session_id)?;
                if !session.record.status.is_live() {
                    return Some(false);
                }
                let first = session.activity.first_at.load(Ordering::SeqCst);
                let last = session.activity.last_at.load(Ordering::SeqCst);
                // Nothing printed at all is not a settled CLI, it is a silent one.
                Some(first > 0 && now_millis().saturating_sub(last) >= quiet_ms)
            })
            .unwrap_or(false)
    }

    /// The bounded copy of a captured session's output, and whether the start
    /// of it was dropped. `None` when that session did not ask to be captured —
    /// a worker's output is never readable this way.
    pub fn captured_output(&self, session_id: &str) -> Option<(String, bool)> {
        self.capture_snapshot(session_id)
            .map(|(text, truncated, _)| (text, truncated))
    }

    /// The capture buffer together with the two counters that describe it.
    ///
    /// All three come from one hold of the text lock. Read separately, the
    /// reader thread could overflow the buffer between the text and the count,
    /// and the parser's cursor — which is `stored - dropped` — would then point
    /// somewhere the snapshot never covered. That skew is permanent: every
    /// later poll inherits it, and the output it skips is never parsed and
    /// never reported as lost. This is the same rule `OutputReplayState`
    /// already follows for its own text and metadata.
    /// Whether the table still holds this session at all.
    ///
    /// `capture_snapshot` returning `None` conflates "capture is switched off"
    /// with "there is no such session", and the two need opposite handling: the
    /// first is a gated pane to re-enable, the second is a process that is gone.
    pub fn has_session(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .map(|sessions| sessions.contains_key(session_id))
            .unwrap_or(false)
    }

    pub fn capture_snapshot(&self, session_id: &str) -> Option<(String, bool, usize)> {
        let capture = self
            .sessions
            .lock()
            .ok()?
            .get(session_id)
            .map(|session| Arc::clone(&session.capture))?;
        if !capture.enabled.load(Ordering::SeqCst) {
            return None;
        }
        let text = capture.text.lock().ok()?;
        let snapshot = (
            text.clone(),
            capture.truncated.load(Ordering::SeqCst),
            capture.dropped.load(Ordering::SeqCst),
        );
        drop(text);
        Some(snapshot)
    }

    /// Returns only output after `output_cursor`, plus the counters needed to
    /// reconcile a cursor across a bounded buffer. Unlike `capture_snapshot`,
    /// an idle call does not clone the retained terminal history.
    pub fn capture_snapshot_from(
        &self,
        session_id: &str,
        output_cursor: usize,
    ) -> Option<(String, bool, usize, usize)> {
        let capture = self
            .sessions
            .lock()
            .ok()?
            .get(session_id)
            .map(|session| Arc::clone(&session.capture))?;
        capture.snapshot_from(output_cursor)
    }

    /// Bounded terminal output retained for a late or remounted renderer.
    pub fn output_replay(&self, session_id: &str) -> Option<RuntimeOutputReplay> {
        self.output_replay_from(session_id, None)
    }

    pub fn output_replay_from(
        &self,
        session_id: &str,
        from_sequence: Option<u64>,
    ) -> Option<RuntimeOutputReplay> {
        let replay = self
            .sessions
            .lock()
            .ok()?
            .get(session_id)
            .map(|session| Arc::clone(&session.replay))?;
        replay.snapshot_from(from_sequence)
    }

    /// Pauses the in-memory parser copy around credential and permission UI.
    /// Raw output still streams to the visible terminal.
    pub fn set_capture_enabled(
        &self,
        session_id: &str,
        enabled: bool,
        clear: bool,
    ) -> Result<(), String> {
        let capture = self
            .sessions
            .lock()
            .map_err(|_| "The session table is unavailable.".to_string())?
            .get(session_id)
            .map(|session| Arc::clone(&session.capture))
            .ok_or_else(|| "That session does not exist.".to_string())?;
        if clear {
            // One hold of the text lock for all three, exactly as `push` takes
            // it. Zeroing the counters after releasing it let a chunk overflow
            // the freshly cleared buffer in between: the loss was then reported
            // as `dropped = 0, truncated = false`, so the cursor arithmetic saw
            // no gap and no truncation notice was ever emitted.
            let mut text = capture
                .text
                .lock()
                .map_err(|_| "That session's capture buffer is unavailable.".to_string())?;
            text.clear();
            capture.char_count.store(0, Ordering::SeqCst);
            capture.truncated.store(false, Ordering::SeqCst);
            capture.dropped.store(0, Ordering::SeqCst);
            // Published while the buffer lock is still held, so a writer that
            // has already passed its own `enabled` check cannot append to the
            // buffer this call just cleared.
            capture.enabled.store(enabled, Ordering::SeqCst);
            return Ok(());
        }
        capture.enabled.store(enabled, Ordering::SeqCst);
        Ok(())
    }

    /// The live session a pane owns, if it has one.
    pub fn session_for_terminal(
        &self,
        terminal_configuration_id: &str,
    ) -> Option<RuntimeSessionRecord> {
        self.sessions
            .lock()
            .ok()?
            .values()
            .find(|session| {
                session.record.status.is_live()
                    && session.record.terminal_configuration_id.as_deref()
                        == Some(terminal_configuration_id)
            })
            .map(|session| session.record.clone())
    }

    pub fn get_session(&self, session_id: &str) -> Option<RuntimeSessionRecord> {
        self.sessions
            .lock()
            .ok()?
            .get(session_id)
            .map(|session| session.record.clone())
    }

    pub fn list_sessions(&self) -> Vec<RuntimeSessionRecord> {
        self.sessions
            .lock()
            .map(|sessions| {
                let mut records: Vec<RuntimeSessionRecord> = sessions
                    .values()
                    .map(|session| session.record.clone())
                    .collect();
                records.sort_by(|a, b| a.id.cmp(&b.id));
                records
            })
            .unwrap_or_default()
    }

    /// Session ids paired with the pid of the process they own, for sessions
    /// that still have one.
    ///
    /// The pids themselves never leave Rust anywhere else, and they do not
    /// leave here either — this is consumed by the resource sampler in the same
    /// process. A session that has exited, or never spawned, is absent rather
    /// than present with a placeholder: the sampler's contract is that every
    /// pid it is handed is one worth looking up.
    pub fn live_process_ids(&self) -> Vec<(String, u32)> {
        self.sessions
            .lock()
            .map(|sessions| {
                let mut pairs: Vec<(String, u32)> = sessions
                    .values()
                    .filter(|session| !session.exited.load(Ordering::SeqCst))
                    .filter_map(|session| {
                        session
                            .process_id
                            .map(|pid| (session.record.id.clone(), pid))
                    })
                    .collect();
                pairs.sort_by(|a, b| a.0.cmp(&b.0));
                pairs
            })
            .unwrap_or_default()
    }

    /// The process leader for one exact session, kept inside Rust so activity
    /// probing can walk only that terminal's process tree. The pid is never
    /// sent to the renderer and is never resolved by project or pane alone.
    pub fn process_id(&self, session_id: &str) -> Option<u32> {
        self.sessions
            .lock()
            .ok()?
            .get(session_id)
            .and_then(|session| session.process_id)
    }

    fn set_status(
        &self,
        session_id: &str,
        status: RuntimeSessionStatus,
        summary: &str,
        events: &Arc<dyn SessionEvents>,
    ) {
        let owner = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get_mut(session_id) else {
                return;
            };
            // A child can finish between two startup instructions. No live
            // transition is ever allowed to resurrect its terminal record.
            if session.record.status.is_terminal() && status.is_live() {
                return;
            }
            // `Stopping` is live, so the rule above does not cover it — and a
            // stop that lands between the placeholder going into the table and
            // startup publishing Running used to be overwritten by that
            // Running. The child had already been signalled, so when it was
            // reaped `finish` no longer saw Stopping and recorded the operator's
            // own stop as a **failure**. Once a stop has been asked for, nothing
            // may put the session back to running.
            if session.record.status == RuntimeSessionStatus::Stopping
                && status != RuntimeSessionStatus::Stopping
                && !status.is_terminal()
            {
                return;
            }
            session.record.status = status;
            session.owner()
        };

        events.status(RuntimeStatusEvent {
            owner,
            status,
            timestamp: now_millis(),
            summary: redact(summary),
        });
    }

    /// Takes a slot for this launch, or explains why there is none.
    ///
    /// Admission and registration happen under one lock so two parallel starts
    /// can never both pass the same check: the placeholder is in the table
    /// before the lock is released, and is removed again if the spawn fails.
    fn reserve(
        &self,
        record: &RuntimeSessionRecord,
        maximum: u32,
        capture_output: bool,
        accepts_input: bool,
    ) -> Result<(), String> {
        if maximum == 0 {
            return Err("This workspace is configured to run no sessions.".to_string());
        }
        let machine_maximum = machine_session_capacity();
        if maximum > machine_maximum {
            return Err(format!(
                "This computer supports at most {machine_maximum} terminals at once. Close one before opening another."
            ));
        }

        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| "The session table is unavailable.".to_string())?;

        // A pane owns at most one live session *per surface*: its terminal and
        // its chat are two faces of one unit and may coexist, but a
        // double-click or a repeated Start all still cannot give one surface
        // two processes.
        if let Some(terminal_id) = record.terminal_configuration_id.as_deref() {
            if sessions.values().any(|session| {
                session.record.status.is_live()
                    && session.record.terminal_configuration_id.as_deref() == Some(terminal_id)
                    && session.record.transport == record.transport
            }) {
                return Err("That terminal already has a running session.".to_string());
            }
        }

        // Capacity counts pane units, not processes: a pane's chat companion
        // rides along without taking a slot. Each transport is still bounded
        // by the same hard ceiling, so the total process count stays finite.
        let live_like_this = sessions
            .values()
            .filter(|session| {
                session.record.status.is_live() && session.record.transport == record.transport
            })
            .count();
        if live_like_this >= machine_maximum as usize {
            return Err(format!(
                "This computer supports at most {machine_maximum} terminals at once. Close one before opening another."
            ));
        }

        if let Some(workspace_id) = record.workspace_configuration_id.as_deref() {
            let live_here = sessions
                .values()
                .filter(|session| {
                    session.record.status.is_live()
                        && session.record.workspace_configuration_id.as_deref()
                            == Some(workspace_id)
                        // Workspace concurrency is the pane policy. The
                        // terminal-less Manager Brain consumes the global
                        // process ceiling, but never one of the pane slots the
                        // allocator and UI report as available.
                        && session.record.terminal_configuration_id.is_some()
                        // One pane unit is one slot however many surfaces it
                        // has open, so only sessions of the same transport
                        // compete for the pane policy's slots.
                        && session.record.transport == record.transport
                })
                .count();
            if live_here >= maximum as usize {
                return Err("Workspace session limit reached.".to_string());
            }
        } else if live_like_this >= maximum as usize {
            return Err("Workspace session limit reached.".to_string());
        }

        sessions.insert(
            record.id.clone(),
            LiveSession {
                record: record.clone(),
                io: Arc::new(SessionIo::default()),
                process_id: None,
                exited: Arc::new(AtomicBool::new(false)),
                accepts_input,
                capture: Arc::new(OutputCapture {
                    enabled: AtomicBool::new(capture_output),
                    ..OutputCapture::default()
                }),
                replay: Arc::new(OutputReplayBuffer::default()),
                activity: Arc::new(OutputActivity::default()),
            },
        );
        Ok(())
    }

    /// Starts a validated launch. The plan is built by [`plan_launch`], so no
    /// path or argument here came from the renderer.
    ///
    /// Several sessions may run at once; each gets its own PTY, reader thread,
    /// waiter thread, output sequence and handles. The only shared step is
    /// taking a slot, which happens before anything is spawned.
    pub fn start_session(
        self: &Arc<Self>,
        plan: &LaunchPlan,
        request: SessionRequest,
        events: Arc<dyn SessionEvents>,
    ) -> Result<RuntimeSessionRecord, String> {
        // Before the slot is reserved, so a refusal releases nothing.
        validated_extra_environment(&request.extra_environment)?;
        let (columns, rows) = clamp_size(request.columns, request.rows);
        let id = self.next_id();
        let record = RuntimeSessionRecord {
            id: id.clone(),
            project_id: plan.project_id.clone(),
            task_id: request.task_id,
            agent_role: request.agent_role,
            runtime_id: plan.runtime_id.clone(),
            runtime_name: plan.runtime_name.clone(),
            runtime_version: plan.runtime_version.clone(),
            executable_path: plan.executable.to_string_lossy().into_owned(),
            working_directory: if request.expose_working_directory {
                Some(plan.working_directory.to_string_lossy().into_owned())
            } else {
                None
            },
            status: RuntimeSessionStatus::Starting,
            started_at: Some(now_millis()),
            completed_at: None,
            exit_code: None,
            termination_reason: None,
            terminal_columns: columns,
            terminal_rows: rows,
            parent_session_id: None,
            agent_run_id: request.agent_run_id,
            workspace_configuration_id: request.workspace_configuration_id,
            terminal_configuration_id: request.terminal_configuration_id,
            transport: request.transport,
        };
        let owner = SessionOwner {
            session_id: id.clone(),
            project_id: record.project_id.clone(),
            workspace_configuration_id: record.workspace_configuration_id.clone(),
            terminal_configuration_id: record.terminal_configuration_id.clone(),
        };

        // The slot is taken before the process exists, so two parallel starts
        // cannot both believe there was room.
        self.reserve(
            &record,
            request.maximum_concurrent,
            request.capture_output,
            request.accepts_input,
        )?;
        let capture = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&id).map(|entry| Arc::clone(&entry.capture)))
            .unwrap_or_default();
        let replay = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&id).map(|entry| Arc::clone(&entry.replay)))
            .unwrap_or_default();
        let activity = self
            .sessions
            .lock()
            .ok()
            .and_then(|sessions| sessions.get(&id).map(|entry| Arc::clone(&entry.activity)))
            .unwrap_or_default();

        let parent_env: Vec<(String, String)> = std::env::vars().collect();
        let mut environment = child_environment(&parent_env, &plan.forward_environment);
        environment.extend(request.extra_environment.iter().cloned());
        // Applied after the allowlist so an account always wins: this is the
        // whole of account switching, and a stale inherited value silently
        // sending the CLI back to the default login is the bug it must not have.
        if let Some((variable, directory)) = plan.config_home.as_ref() {
            environment.retain(|(key, _)| key != variable);
            environment.push((variable.clone(), directory.display().to_string()));
        }
        // A configured gateway wins the same way: its variables replace any
        // inherited value, because the point of the override is to move the
        // CLI's endpoint and login.
        for (key, value) in &plan.gateway_environment {
            environment.retain(|(existing_key, _)| existing_key != key);
            environment.push((key.clone(), value.clone()));
        }
        // Plugin secrets land last, for the `${PROOFSTACK_PLUGIN_*}` references
        // the MCP config this launch hands the CLI points at. They replace any
        // inherited value of the same name, which nothing else may set: only
        // Rust builds variables in that namespace.
        for (key, value) in &plan.plugin_environment {
            environment.retain(|(existing_key, _)| existing_key != key);
            environment.push((key.clone(), value.clone()));
        }
        // Goose exposes its autonomous mode only through GOOSE_MODE. Apply it
        // last so the app's explicit Auto choice wins over inherited config.
        for (key, value) in
            crate::agents::auto_launch_environment_for_mode(&plan.runtime_id, plan.auto_mode)
        {
            environment.retain(|(existing_key, _)| existing_key != &key);
            environment.push((key, value));
        }
        let arguments: Vec<&str> = plan.args.iter().map(String::as_str).collect();
        let spawn_started = Instant::now();
        let spawned = match request.transport {
            SessionTransport::Pty => spawn_pty(
                &plan.executable,
                &arguments,
                &plan.working_directory,
                &environment,
                columns,
                rows,
            ),
            SessionTransport::Pipes => spawn_pipes(
                &plan.executable,
                &arguments,
                &plan.working_directory,
                &environment,
            ),
        };
        crate::timing::emit(
            "pty.spawn",
            spawn_started.elapsed().as_millis(),
            &format!("{} {} ({} args)", id, plan.runtime_id, arguments.len()),
        );

        let spawned = match spawned {
            Ok(spawned) => spawned,
            Err(error) => {
                // Release the reserved slot: a failed start must not consume
                // capacity that no process is using.
                if let Ok(mut sessions) = self.sessions.lock() {
                    sessions.remove(&id);
                }
                events.status(RuntimeStatusEvent {
                    owner,
                    status: RuntimeSessionStatus::Failed,
                    timestamp: now_millis(),
                    summary: redact(&error),
                });
                return Err(redact(&error));
            }
        };

        // Per session, never shared: a gap in one pane's numbering says nothing
        // about any other pane.
        let sequence = Arc::new(AtomicU64::new(0));
        let io = Arc::new(SessionIo {
            // Headless pipe runs receive their complete prompt as argv. Keep
            // their stdin closed: Codex treats a piped stdin as an additional
            // prompt and waits for EOF before answering. A PTY still needs its
            // master writer held even when input is refused, or the child sees
            // the terminal disappear as soon as it starts.
            writer: Mutex::new(match request.transport {
                SessionTransport::Pipes => request.accepts_input.then_some(spawned.writer),
                SessionTransport::Pty => Some(spawned.writer),
            }),
            master: Mutex::new(spawned.master),
            killer: Mutex::new(Some(spawned.killer)),
        });
        let exited = Arc::new(AtomicBool::new(false));

        // Whether a stop arrived while this was starting.
        //
        // `reserve` puts a placeholder in the table so two starts cannot claim
        // one pane, and that placeholder has no process id and no killer. A
        // stop landing before the real handles are installed therefore signals
        // nothing at all — it only marks the record `Stopping`. Left there, the
        // child runs on with no way to reach it, holding the pane and one of
        // the sixteen slots for the rest of the session. The signal is sent
        // here instead, now that there is something to send it to.
        let stop_requested = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "The session table is unavailable.".to_string())?;
            let Some(slot) = sessions.get_mut(&id) else {
                return Err("The session was cancelled while it was starting.".to_string());
            };
            slot.io = Arc::clone(&io);
            slot.process_id = spawned.process_id;
            slot.exited = Arc::clone(&exited);
            slot.record.status == RuntimeSessionStatus::Stopping
        };

        // Reader: PTY bytes to the owning pane. Escape sequences are never
        // interpreted here — the terminal emulator does that. The thread takes
        // no lock, so a flood in one pane cannot stall another.
        {
            let owner = owner.clone();
            let events = Arc::clone(&events);
            let sequence = Arc::clone(&sequence);
            let reader = spawned.reader;
            let activity = Arc::clone(&activity);
            let capture = Arc::clone(&capture);
            let replay = Arc::clone(&replay);
            // Process launch -> first byte of output is the CLI's own cold
            // start, and it is invisible from anywhere else.
            let session_id = id.clone();
            std::thread::spawn(move || {
                pump_session_output(
                    reader,
                    owner,
                    events,
                    sequence,
                    activity,
                    capture,
                    replay,
                    spawn_started,
                    session_id,
                );
            });
        }

        if stop_requested {
            // Asked to stop before there was anything to stop. `set_status`
            // refuses to publish Running over `Stopping`, so the record is
            // already right; what was missing is the signal.
            request_termination(spawned.process_id);
            if let Ok(mut killer) = io.killer.lock() {
                if let Some(killer) = killer.as_mut() {
                    let _ = killer.kill();
                }
            }
        } else {
            // Running is published before the waiter exists. A command that
            // exits immediately may therefore move Running -> Completed before
            // this method returns, but can never move Completed -> Running
            // afterward.
            self.set_status(
                &id,
                RuntimeSessionStatus::Running,
                "Session started.",
                &events,
            );
        }

        // Waiter: owns the child, so the exit is observed exactly once.
        {
            let session_id = id.clone();
            let events = Arc::clone(&events);
            let manager = Arc::clone(self);
            let exited = Arc::clone(&exited);
            let mut child = spawned.child;
            std::thread::spawn(move || {
                let status = child.wait();
                let exit_code = status.as_ref().ok().map(|status| status.exit_code() as i32);
                manager.finish(&session_id, exit_code, &events);
                // Stop/restart callers may proceed only after the old record is
                // terminal and its exit event has been emitted.
                exited.store(true, Ordering::SeqCst);
            });
        }

        let started = self.get_session(&id).unwrap_or(record);
        self.prune_replaced_pane_session(&started);
        Ok(started)
    }

    /// Records the exit once and releases the process handles.
    fn finish(&self, session_id: &str, exit_code: Option<i32>, events: &Arc<dyn SessionEvents>) {
        let mut termination_reason = "The process exited.".to_string();
        let mut status = RuntimeSessionStatus::Completed;

        // The table is released before the PTY handles are dropped, so a slow
        // close in one session never delays another pane's input or status.
        let (owner, io) = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get_mut(session_id) else {
                return;
            };
            if session.record.status.is_terminal() {
                return;
            }

            if session.record.status == RuntimeSessionStatus::Stopping {
                status = RuntimeSessionStatus::Stopped;
                termination_reason = "Stopped from FlagForge AI.".to_string();
            } else if exit_code.unwrap_or(0) != 0 {
                status = RuntimeSessionStatus::Failed;
                termination_reason = "The process exited with a failure code.".to_string();
            }

            session.record.status = status;
            session.record.exit_code = exit_code;
            session.record.completed_at = Some(now_millis());
            session.record.termination_reason = Some(termination_reason.clone());
            let result = (session.owner(), Arc::clone(&session.io));
            Self::prune_finished_locked(&mut sessions);
            result
        };

        // Closing these releases the PTY and any reader still blocked on it.
        io.release();
        if let Ok(mut killer) = io.killer.lock() {
            *killer = None;
        }

        events.status(RuntimeStatusEvent {
            owner: owner.clone(),
            status,
            timestamp: now_millis(),
            summary: termination_reason.clone(),
        });
        events.exited(RuntimeExitEvent {
            owner,
            exit_code,
            termination_reason,
            timestamp: now_millis(),
        });
    }

    /// The I/O handles for one session, if it is running. The table lock is held
    /// only for this lookup — never while the PTY is actually touched.
    fn running_io(&self, session_id: &str) -> Result<Option<Arc<SessionIo>>, String> {
        let sessions = self
            .sessions
            .lock()
            .map_err(|_| "The session table is unavailable.".to_string())?;
        let session = sessions
            .get(session_id)
            .ok_or_else(|| "That session does not exist.".to_string())?;

        Ok((session.record.status == RuntimeSessionStatus::Running)
            .then(|| Arc::clone(&session.io)))
    }

    /// Writes user keystrokes to one explicit session. Never logged or stored.
    ///
    /// The id is looked up exactly: input for a session that does not exist is
    /// refused rather than delivered to whatever session happens to be running.
    pub fn write_input(&self, session_id: &str, data: &[u8]) -> Result<(), String> {
        if data.len() > MAX_MESSAGE_BYTES {
            return Err("That input is too large for one message.".to_string());
        }

        // The Manager Brain is the one session nothing may be written to. Its
        // whole request is already on its command line, so a write here would
        // be a bug — and a bug that types into a planning session is exactly
        // the one worth making impossible rather than unlikely.
        let refuses = self
            .sessions
            .lock()
            .map(|sessions| {
                sessions
                    .get(session_id)
                    .is_some_and(|session| !session.accepts_input)
            })
            .unwrap_or(false);
        if refuses {
            return Err("That session does not accept input.".to_string());
        }

        let io = self
            .running_io(session_id)?
            .ok_or_else(|| "That session is not running.".to_string())?;

        let mut writer = io
            .writer
            .lock()
            .map_err(|_| "That session is not accepting input.".to_string())?;
        let writer = writer
            .as_mut()
            .ok_or_else(|| "That session is not accepting input.".to_string())?;
        writer
            .write_all(data)
            .map_err(|_| "The session did not accept that input.".to_string())?;
        writer
            .flush()
            .map_err(|_| "The session did not accept that input.".to_string())
    }

    /// Submits one complete prompt through the same bracketed-paste path used
    /// by Tauri and by the transport-neutral remote facade.
    pub fn submit_prompt(&self, session_id: &str, prompt: &str) -> Result<(), String> {
        if prompt.trim().is_empty() || prompt.len() > MAX_MESSAGE_BYTES {
            return Err("A session message needs text and must fit one message.".to_string());
        }
        let runtime_id = self
            .get_session(session_id)
            .map(|record| record.runtime_id)
            .ok_or_else(|| "That session does not exist.".to_string())?;
        for step in crate::execute::submission_steps(&runtime_id, prompt) {
            self.write_input(session_id, &step.bytes)?;
            if step.settle_ms > 0 {
                std::thread::sleep(Duration::from_millis(step.settle_ms));
            }
        }
        Ok(())
    }

    /// Interrupts what a session is doing without ending the session.
    ///
    /// This is the Ctrl-C a user would press. On a PTY that is exactly what is
    /// sent — one `ETX` byte through the terminal, whose line discipline turns
    /// it into `SIGINT` for whatever is in the foreground, so a CLI's own
    /// "press again to exit" handling works the way its authors wrote it. A
    /// piped session has no terminal to press a key on, so the same signal goes
    /// to its process group directly.
    ///
    /// A session that refuses input still interrupts: stopping work is not
    /// typing into it, and the one session that refuses input — the Manager
    /// Brain — is exactly the one worth being able to stop.
    pub fn interrupt_session(&self, session_id: &str) -> Result<(), String> {
        let (transport, process_id) = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| "The session table is unavailable.".to_string())?;
            let session = sessions
                .get(session_id)
                .ok_or_else(|| "That session does not exist.".to_string())?;
            if session.record.status != RuntimeSessionStatus::Running {
                return Err("That session is not running.".to_string());
            }
            (session.record.transport, session.process_id)
        };

        if transport == SessionTransport::Pipes {
            signal_tree(process_id, SIGNAL_INTERRUPT);
            return Ok(());
        }

        let io = self
            .running_io(session_id)?
            .ok_or_else(|| "That session is not running.".to_string())?;
        let mut writer = io
            .writer
            .lock()
            .map_err(|_| "That session is not accepting input.".to_string())?;
        let writer = writer
            .as_mut()
            .ok_or_else(|| "That session is not accepting input.".to_string())?;
        writer
            .write_all(&[INTERRUPT_BYTE])
            .and_then(|()| writer.flush())
            .map_err(|_| "That session could not be interrupted.".to_string())
    }

    pub fn resize_session(&self, session_id: &str, columns: u16, rows: u16) -> Result<(), String> {
        let (columns, rows) = clamp_size(columns, rows);

        // Not an error when the session is winding down: a pane can resize at
        // any time, and only this session's PTY is ever touched.
        let Some(io) = self.running_io(session_id)? else {
            return Ok(());
        };

        if let Ok(master) = io.master.lock() {
            if let Some(master) = master.as_ref() {
                master
                    .resize(PtySize {
                        rows,
                        cols: columns,
                        pixel_width: 0,
                        pixel_height: 0,
                    })
                    .map_err(|_| "The terminal could not be resized.".to_string())?;
            }
        }

        if let Ok(mut sessions) = self.sessions.lock() {
            if let Some(session) = sessions.get_mut(session_id) {
                session.record.terminal_columns = columns;
                session.record.terminal_rows = rows;
            }
        }
        Ok(())
    }

    /// Marks a session stopping and asks it to exit. Returns what the caller
    /// needs to wait on, so several stops can share one grace period instead of
    /// queueing three seconds each.
    fn request_stop(
        &self,
        session_id: &str,
        events: &Arc<dyn SessionEvents>,
    ) -> Result<Option<PendingStop>, String> {
        let (process_id, exited, io) = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "The session table is unavailable.".to_string())?;
            // A record the manager has never heard of — or has already pruned —
            // has nothing left to signal. That is the *most* confirmed a stop
            // can be, not a failure: after an app relaunch every session id a
            // saved agent names is gone, and treating that as "the process has
            // not ended yet" made Restart refuse for every agent of every
            // restored run — the one recovery the app itself asks for.
            let Some(session) = sessions.get_mut(session_id) else {
                return Ok(None);
            };

            if session.record.status.is_terminal() {
                return Ok(None);
            }
            session.record.status = RuntimeSessionStatus::Stopping;
            // Emit while the table lock still excludes `finish`, so observers
            // can never receive a terminal event followed by this live one.
            events.status(RuntimeStatusEvent {
                owner: session.owner(),
                status: RuntimeSessionStatus::Stopping,
                timestamp: now_millis(),
                summary: "Stopping the session.".to_string(),
            });
            (
                session.process_id,
                Arc::clone(&session.exited),
                Arc::clone(&session.io),
            )
        };

        request_termination(process_id);
        Ok(Some(PendingStop {
            session_id: session_id.to_string(),
            finalized: exited,
            io,
        }))
    }

    fn wait_for_finalization(pending: &[PendingStop], timeout: Duration) {
        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline
            && pending
                .iter()
                .any(|entry| !entry.finalized.load(Ordering::SeqCst))
        {
            std::thread::sleep(STOP_POLL);
        }
    }

    /// Waits out one shared grace period, force-kills what remains, and then
    /// waits for the waiter to publish the terminal record. Only those ids are
    /// confirmed stopped; callers must retain every other live record.
    fn await_exit(pending: &[PendingStop]) -> Vec<String> {
        Self::wait_for_finalization(pending, GRACEFUL_STOP);

        let mut outstanding = false;
        for entry in pending {
            if entry.finalized.load(Ordering::SeqCst) {
                continue;
            }
            // A cleared killer means `finish` is already running for this
            // session — it releases the handles before the waiter publishes
            // `finalized`. That is a process which has stopped, not one that
            // ignored the signal, and gating the extra wait on a *successful*
            // kill is what reported those as failures: a child that exited a
            // few milliseconds before the deadline had its stop rejected, and
            // a workspace deletion refused on the strength of it.
            outstanding = true;
            if let Ok(mut killer) = entry.io.killer.lock() {
                if let Some(killer) = killer.as_mut() {
                    let _ = killer.kill();
                }
            }
        }

        if outstanding {
            Self::wait_for_finalization(pending, FORCED_STOP_WAIT);
        }

        pending
            .iter()
            .filter(|entry| entry.finalized.load(Ordering::SeqCst))
            .map(|entry| entry.session_id.clone())
            .collect()
    }

    /// Graceful first, force only if the process outlives the grace period.
    /// Stopping one session never touches any other.
    pub fn stop_session(
        &self,
        session_id: &str,
        events: &Arc<dyn SessionEvents>,
    ) -> Result<(), String> {
        let Some(pending) = self.request_stop(session_id, events)? else {
            return Ok(());
        };
        if Self::await_exit(std::slice::from_ref(&pending)).is_empty() {
            return Err(
                "The process did not stop, so FlagForge AI kept its session attached.".to_string(),
            );
        }
        Ok(())
    }

    /// Stops many sessions on one shared grace period rather than one each:
    /// every process is signalled first, then all of them are waited on
    /// together, so stopping sixteen panes takes as long as stopping one.
    pub fn stop_sessions(&self, ids: &[String], events: &Arc<dyn SessionEvents>) -> Vec<String> {
        let mut pending = Vec::new();
        let mut stopped = Vec::new();

        for id in ids {
            match self.request_stop(id, events) {
                Ok(Some(handles)) => pending.push(handles),
                // Already terminal is confirmed stopped.
                Ok(None) => stopped.push(id.clone()),
                Err(_) => {}
            }
        }

        stopped.extend(Self::await_exit(&pending));
        // Preserve caller order and do not return an id twice.
        ids.iter()
            .filter(|id| stopped.contains(id))
            .fold(Vec::new(), |mut confirmed, id| {
                if !confirmed.contains(id) {
                    confirmed.push(id.clone());
                }
                confirmed
            })
    }

    /// Every live session a workspace owns, panes and pane-less alike.
    ///
    /// `live_in_workspace` is the *pane* view — it answers "how many of this
    /// workspace's terminal slots are busy" and deliberately omits the
    /// terminal-less Manager Brain. Stopping is not a pane question: a Manager
    /// session left running after Stop-all keeps its PTY and one of the sixteen
    /// global slots, with nothing in the UI able to reach it.
    pub fn live_session_ids_owned_by(&self, workspace_configuration_id: &str) -> Vec<String> {
        self.sessions
            .lock()
            .map(|sessions| {
                let mut ids: Vec<(String, Option<u64>)> = sessions
                    .values()
                    .filter(|session| {
                        session.record.status.is_live()
                            && session.record.workspace_configuration_id.as_deref()
                                == Some(workspace_configuration_id)
                    })
                    .map(|session| (session.record.id.clone(), session.record.started_at))
                    .collect();
                ids.sort_by(|left, right| left.1.cmp(&right.1).then(left.0.cmp(&right.0)));
                ids.into_iter().map(|(id, _)| id).collect()
            })
            .unwrap_or_default()
    }

    /// Stops every live session of one saved workspace, including its Manager.
    pub fn stop_workspace_sessions(
        &self,
        workspace_configuration_id: &str,
        events: &Arc<dyn SessionEvents>,
    ) -> Vec<String> {
        let ids = self.live_session_ids_owned_by(workspace_configuration_id);
        self.stop_sessions(&ids, events)
    }

    /// Stops every live session in the app, whatever workspace owns it.
    ///
    /// This is the status bar's Kill All. It goes through the same
    /// `stop_sessions` path as every other stop — one shared grace period, then
    /// the force — so a pane killed from here finalises exactly as it would if
    /// it had been closed from its own workspace. Returns what it stopped, so
    /// the caller can say how many.
    pub fn stop_all_live_sessions(&self, events: &Arc<dyn SessionEvents>) -> Vec<String> {
        let ids: Vec<String> = self
            .sessions
            .lock()
            .map(|sessions| {
                sessions
                    .values()
                    .filter(|session| session.record.status.is_live())
                    .map(|session| session.record.id.clone())
                    .collect()
            })
            .unwrap_or_default();

        self.stop_sessions(&ids, events)
    }

    /// Stops every session for one project — used when a project is forgotten.
    pub fn stop_project_sessions(&self, project_id: &str, events: &Arc<dyn SessionEvents>) {
        let ids: Vec<String> = self
            .sessions
            .lock()
            .map(|sessions| {
                sessions
                    .values()
                    .filter(|session| {
                        session.record.project_id == project_id && session.record.status.is_live()
                    })
                    .map(|session| session.record.id.clone())
                    .collect()
            })
            .unwrap_or_default();

        self.stop_sessions(&ids, events);
    }

    /// Last-resort cleanup on app exit: no child FlagForge AI started outlives it.
    ///
    /// Only sessions in this table are touched, so an unrelated CLI the user
    /// started in their own terminal is never signalled. Every child is asked
    /// to exit first and then waited on together — one grace period for the
    /// whole app, not one per terminal.
    pub fn shutdown(&self) {
        let pending: Vec<PendingStop> = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            sessions
                .values_mut()
                .filter(|session| session.record.status.is_live())
                .map(|session| {
                    request_termination(session.process_id);
                    PendingStop {
                        session_id: session.record.id.clone(),
                        finalized: Arc::clone(&session.exited),
                        io: Arc::clone(&session.io),
                    }
                })
                .collect()
        };

        // Released before the wait: nothing else should queue behind shutdown.
        for entry in &pending {
            entry.io.release();
        }

        let deadline = std::time::Instant::now() + SHUTDOWN_GRACE;
        while std::time::Instant::now() < deadline
            && pending
                .iter()
                .any(|entry| !entry.finalized.load(Ordering::SeqCst))
        {
            std::thread::sleep(STOP_POLL);
        }

        for entry in &pending {
            if entry.finalized.load(Ordering::SeqCst) {
                continue;
            }
            if let Ok(mut killer) = entry.io.killer.lock() {
                if let Some(killer) = killer.as_mut() {
                    let _ = killer.kill();
                }
            }
        }
    }
}

/// Asks a process to exit. Unix gets `SIGTERM`, which is what a terminal sends
/// when it is closed; the forced kill is the caller's bounded fallback.
fn request_termination(process_id: Option<u32>) {
    signal_tree(process_id, SIGNAL_TERMINATE);
}

#[cfg(unix)]
const SIGNAL_TERMINATE: i32 = libc::SIGTERM;
#[cfg(unix)]
const SIGNAL_INTERRUPT: i32 = libc::SIGINT;
#[cfg(not(unix))]
const SIGNAL_TERMINATE: i32 = 15;
#[cfg(not(unix))]
const SIGNAL_INTERRUPT: i32 = 2;

/// Signals a session's whole process tree, not just the process FlagForge AI
/// spawned.
///
/// A coding CLI is a supervisor: it runs `npm test`, a language server, a
/// sandbox helper. Signalling only the leader left those behind holding the
/// project folder and, on a PTY, the terminal. Both spawn paths put the child
/// in its own process group — a PTY session does it by definition, and
/// [`spawn_pipes`] calls `setsid` for exactly this reason — so the group is the
/// tree, and `killpg` reaches all of it.
///
/// The group is verified to *be* this child before anything is sent: if the
/// child is not its own group leader the group is somebody else's, quite
/// possibly FlagForge AI's own, and only the child itself is signalled.
fn signal_tree(process_id: Option<u32>, signal: i32) {
    let Some(process_id) = process_id else {
        return;
    };
    #[cfg(unix)]
    {
        let pid = process_id as libc::pid_t;
        // SAFETY: `getpgid` with a pid this process spawned; it only reads.
        let group = unsafe { libc::getpgid(pid) };
        if group == pid {
            // SAFETY: `killpg` with a group this process created, whose leader
            // is the child we spawned, and a constant signal.
            unsafe {
                libc::killpg(group, signal);
            }
        } else {
            // SAFETY: `kill` with a pid this process spawned and a constant
            // signal.
            unsafe {
                libc::kill(pid, signal);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (process_id, signal);
    }
}

struct SpawnedPty {
    /// None for a pipe-wired session: nothing to resize, nothing to release.
    master: Option<Box<dyn portable_pty::MasterPty + Send>>,
    reader: Box<dyn Read + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    process_id: Option<u32>,
}

/// Spawns one executable on a PTY. Native programs receive a path and argument
/// list directly; Windows command shims are adapted by `process::invocation`
/// to the fixed `ComSpec` trampoline required by `CreateProcess`.
fn spawn_pty(
    executable: &Path,
    args: &[&str],
    working_directory: &Path,
    environment: &[(String, String)],
    columns: u16,
    rows: u16,
) -> Result<SpawnedPty, String> {
    let pty = NativePtySystem::default();
    let pair = pty
        .openpty(PtySize {
            rows,
            cols: columns,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| format!("A terminal could not be opened: {error}"))?;

    let launch_args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let invocation = crate::process::invocation(executable, &launch_args);
    let mut command = CommandBuilder::new(&invocation.program);
    command.args(&invocation.args);
    command.cwd(working_directory);
    command.env_clear();
    for (key, value) in environment {
        command.env(key, value);
    }

    let child = pair
        .slave
        .spawn_command(command)
        // portable-pty's message is raw errno text and reads nothing like the
        // rest of the app. The planner normally catches this first with real
        // remediation copy; this only escapes through the window between
        // verify_executable and the spawn, or via a dangling symlink.
        .map_err(|error| {
            let detail = error.to_string();
            if detail.contains("not executable") || detail.contains("EACCES") {
                "That runtime's executable cannot be run. Check its permissions, then refresh detection in Settings.".to_string()
            } else if detail.contains("doesn't exist") || detail.contains("ENOENT") {
                "That runtime's executable is no longer where FlagForge AI found it. Refresh detection in Settings.".to_string()
            } else {
                "The runtime could not be started.".to_string()
            }
        })?;
    // The slave is held by the child; dropping our copy lets the child see EOF.
    drop(pair.slave);

    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|error| format!("The terminal output could not be read: {error}"))?;
    let writer = pair
        .master
        .take_writer()
        .map_err(|error| format!("The terminal input could not be opened: {error}"))?;

    let process_id = child.process_id();
    let killer = child.clone_killer();

    Ok(SpawnedPty {
        master: Some(pair.master),
        reader,
        writer,
        child,
        killer,
        process_id,
    })
}

/// Reads the PTY, then emits renderer events on a short coalesce window.
///
/// The blocking reader sits on its own thread so a 8ms flush wait cannot
/// stall the next kernel read. Capture and replay still see every byte, in
/// order; only the webview event rate is reduced.
fn pump_session_output(
    mut reader: Box<dyn Read + Send>,
    owner: SessionOwner,
    events: Arc<dyn SessionEvents>,
    sequence: Arc<AtomicU64>,
    activity: Arc<OutputActivity>,
    capture: Arc<OutputCapture>,
    replay: Arc<OutputReplayBuffer>,
    spawn_started: Instant,
    session_id: String,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(32);
    std::thread::spawn(move || {
        let mut buffer = [0_u8; READ_BUFFER];
        loop {
            match read_session_output(&mut *reader, &mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    if tx.send(buffer[..read].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let mut carry: Vec<u8> = Vec::new();
    let mut pending = String::new();
    let mut first_byte = true;
    let mut append = |bytes: &[u8], pending: &mut String| {
        if first_byte {
            first_byte = false;
            crate::timing::emit(
                "pty.first_byte",
                spawn_started.elapsed().as_millis(),
                &session_id,
            );
        }
        carry.extend_from_slice(bytes);
        let (complete, remainder) = split_complete_utf8(&carry);
        let text = String::from_utf8_lossy(complete).into_owned();
        carry = remainder.to_vec();
        if text.is_empty() {
            return;
        }
        activity.touch();
        pending.push_str(&text);
    };
    // When the pending batch must go out. Set by the first byte of a batch so
    // later reads cannot keep postponing it.
    let mut flush_at: Option<Instant> = None;
    let mut last_publish: Option<Instant> = None;
    loop {
        let received = if pending.is_empty() {
            flush_at = None;
            match rx.recv() {
                Ok(bytes) => Some(bytes),
                Err(_) => None,
            }
        } else {
            let deadline = *flush_at.get_or_insert_with(|| {
                let streaming = last_publish.is_some_and(|at| {
                    at.elapsed() < Duration::from_millis(OUTPUT_STREAMING_WINDOW_MS)
                });
                Instant::now()
                    + Duration::from_millis(if streaming {
                        OUTPUT_STREAM_COALESCE_MS
                    } else {
                        OUTPUT_COALESCE_MS
                    })
            });
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(bytes) => Some(bytes),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    publish_session_output(&owner, &events, &sequence, &capture, &replay, &pending);
                    pending.clear();
                    last_publish = Some(Instant::now());
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
            }
        };
        let Some(bytes) = received else {
            if !pending.is_empty() {
                publish_session_output(&owner, &events, &sequence, &capture, &replay, &pending);
            }
            break;
        };
        append(&bytes, &mut pending);
        if pending.len() >= MAX_OUTPUT_CHUNK {
            publish_session_output(&owner, &events, &sequence, &capture, &replay, &pending);
            pending.clear();
        }

        // Do not wait for the reader queue to become empty before publishing.
        // A CLI that redraws continuously can keep try_recv() successful for
        // an entire turn; flushing only after that loop meant neither xterm nor
        // the Swarm parser saw output until the CLI finally went quiet.
        let mut drained_bytes = bytes.len();
        while drained_bytes < MAX_OUTPUT_DRAIN_BYTES {
            match rx.try_recv() {
                Ok(more) => {
                    drained_bytes += more.len();
                    append(&more, &mut pending);
                    if pending.len() >= MAX_OUTPUT_CHUNK {
                        publish_session_output(
                            &owner, &events, &sequence, &capture, &replay, &pending,
                        );
                        pending.clear();
                    }
                }
                Err(_) => break,
            }
        }
    }
}

fn publish_session_output(
    owner: &SessionOwner,
    events: &Arc<dyn SessionEvents>,
    sequence: &AtomicU64,
    capture: &OutputCapture,
    replay: &OutputReplayBuffer,
    text: &str,
) {
    if text.is_empty() {
        return;
    }
    for chunk in chunk_on_char_boundary(text, MAX_OUTPUT_CHUNK) {
        capture.push(chunk);
        let current = sequence.fetch_add(1, Ordering::SeqCst);
        replay.push(chunk, current + 1);
        events.output(RuntimeOutputEvent {
            owner: owner.clone(),
            sequence: current,
            data: chunk.to_string(),
        });
    }
}

/// An OS signal can interrupt an otherwise healthy PTY read. Keep the same
/// reader alive: dropping it leaves a running child with no output consumer.
fn read_session_output(reader: &mut dyn Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    loop {
        match reader.read(buffer) {
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

/// Interleaves the chunks two pump threads send, as one blocking reader.
///
/// Exists so a pipe-wired session presents the same single `reader` a PTY
/// does: stdout and stderr both land here in arrival order, and EOF is
/// reported once both have closed.
struct ChannelReader {
    receiver: std::sync::mpsc::Receiver<Vec<u8>>,
    pending: Vec<u8>,
}

impl Read for ChannelReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.pending.is_empty() {
            match self.receiver.recv() {
                Ok(chunk) => self.pending = chunk,
                // Every sender gone means both streams closed: clean EOF.
                Err(_) => return Ok(0),
            }
        }
        let take = self.pending.len().min(buf.len());
        buf[..take].copy_from_slice(&self.pending[..take]);
        self.pending.drain(..take);
        Ok(take)
    }
}

/// Spawns one executable on plain pipes, for [`SessionTransport::Pipes`].
///
/// Same contract as [`spawn_pty`] — a path and an argument list, a cleared
/// environment — returning the same shape. portable-pty implements its
/// `Child` and `ChildKiller` for `std::process::Child`, so the waiter and stop
/// paths do not know the difference. stderr is merged into the one reader:
/// that is where the CLI reports a refused flag, and losing it made a failed
/// launch look like silence.
fn spawn_pipes(
    executable: &Path,
    args: &[&str],
    working_directory: &Path,
    environment: &[(String, String)],
) -> Result<SpawnedPty, String> {
    use std::process::Stdio;

    let launch_args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let invocation = crate::process::invocation(executable, &launch_args);
    let mut command = crate::process::command(&invocation.program);
    command
        .args(&invocation.args)
        .current_dir(working_directory)
        .env_clear()
        .envs(environment.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Its own session, so the child leads its own process group and stopping it
    // reaches everything it started. A PTY child gets this for free; a piped one
    // would otherwise stay in FlagForge AI's group, where `signal_tree` correctly
    // refuses to signal the group and only the leader would be reached.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: `setsid` is async-signal-safe and touches only the new child,
        // between fork and exec, where nothing else of ours is running.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    let mut child = command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "That runtime's executable is no longer where FlagForge AI found it. Refresh detection in Settings.".to_string()
        } else if error.kind() == std::io::ErrorKind::PermissionDenied {
            "That runtime's executable cannot be run. Check its permissions, then refresh detection in Settings.".to_string()
        } else {
            "The runtime could not be started.".to_string()
        }
    })?;

    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "The session input could not be opened.".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "The session output could not be read.".to_string())?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| "The session output could not be read.".to_string())?;

    let (sender, receiver) = std::sync::mpsc::channel::<Vec<u8>>();
    for stream in [
        Box::new(stdout) as Box<dyn Read + Send>,
        Box::new(stderr) as Box<dyn Read + Send>,
    ] {
        let sender = sender.clone();
        let mut stream = stream;
        std::thread::spawn(move || {
            let mut buffer = [0_u8; READ_BUFFER];
            loop {
                match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if sender.send(buffer[..read].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
    }
    drop(sender);

    let process_id = portable_pty::Child::process_id(&child);
    let killer = portable_pty::ChildKiller::clone_killer(&child);

    Ok(SpawnedPty {
        master: None,
        reader: Box::new(ChannelReader {
            receiver,
            pending: Vec::new(),
        }),
        writer: Box::new(stdin),
        child: Box::new(child),
        killer,
        process_id,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn interrupted_session_output_keeps_reading_the_same_stream() {
        struct InterruptedReader {
            attempts: usize,
        }
        impl std::io::Read for InterruptedReader {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                self.attempts += 1;
                match self.attempts {
                    1 | 2 => Err(std::io::ErrorKind::Interrupted.into()),
                    3 => {
                        buffer[..5].copy_from_slice(b"typed");
                        Ok(5)
                    }
                    _ => Ok(0),
                }
            }
        }
        let mut reader = InterruptedReader { attempts: 0 };
        let mut buffer = [0; 32];
        assert_eq!(
            super::read_session_output(&mut reader, &mut buffer).unwrap(),
            5
        );
        assert_eq!(&buffer[..5], b"typed");
        assert_eq!(
            super::read_session_output(&mut reader, &mut buffer).unwrap(),
            0
        );
    }

    #[test]
    fn permanent_session_output_errors_are_not_retried() {
        struct FailedReader;
        impl std::io::Read for FailedReader {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
        let error = super::read_session_output(&mut FailedReader, &mut [0; 8]).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
    }

    use super::*;
    use crate::runtime::{RuntimeDetection, RuntimeReadiness};
    use crate::testutil::TempDir;
    use std::sync::{mpsc, Barrier};

    fn detection(readiness: RuntimeReadiness, executable: Option<&str>) -> RuntimeDetection {
        RuntimeDetection {
            executable_path: executable.map(|path| path.to_string()),
            ..RuntimeDetection::fixture(runtime::RUNTIME_CLAUDE_CODE, readiness)
        }
    }

    #[test]
    fn windows_runtime_environment_contains_only_non_secret_os_context() {
        for key in [
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "PROGRAMDATA",
            "SystemRoot",
            "ComSpec",
            "PATHEXT",
            "TEMP",
            "TMP",
            "HOMEDRIVE",
            "HOMEPATH",
        ] {
            assert!(WINDOWS_RUNTIME_ENV.contains(&key), "missing {key}");
        }

        for key in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "OPENAI_API_KEY",
            "GITHUB_TOKEN",
        ] {
            assert!(
                !WINDOWS_RUNTIME_ENV.contains(&key),
                "secret key leaked: {key}"
            );
        }
    }

    #[test]
    fn windows_environment_names_match_the_case_windows_uses() {
        assert!(windows_environment_key_matches("Path", "PATH"));
        assert!(windows_environment_key_matches("systemroot", "SystemRoot"));
        assert!(!windows_environment_key_matches(
            "ANTHROPIC_API_KEY",
            "USERPROFILE"
        ));
    }

    /// A launch with no workspace and no pane: the plain single-terminal path.
    fn request() -> SessionRequest {
        SessionRequest::default()
    }

    /// A launch owned by one pane of one saved workspace.
    fn pane_request(workspace: &str, terminal: &str, maximum: u32) -> SessionRequest {
        SessionRequest {
            workspace_configuration_id: Some(workspace.to_string()),
            terminal_configuration_id: Some(terminal.to_string()),
            maximum_concurrent: maximum,
            ..SessionRequest::default()
        }
    }

    fn accept_path(path: &str) -> Result<PathBuf, String> {
        std::fs::canonicalize(path).map_err(|_| "That folder cannot be reached.".to_string())
    }

    /// Collects every event so ordering and content can be asserted.
    #[derive(Default)]
    struct Collector {
        output: Mutex<Vec<RuntimeOutputEvent>>,
        status: Mutex<Vec<RuntimeStatusEvent>>,
        exits: Mutex<Vec<RuntimeExitEvent>>,
        exit_signal: Mutex<Option<mpsc::Sender<()>>>,
    }

    impl SessionEvents for Arc<Collector> {
        fn output(&self, event: RuntimeOutputEvent) {
            self.output.lock().unwrap().push(event);
        }
        fn status(&self, event: RuntimeStatusEvent) {
            self.status.lock().unwrap().push(event);
        }
        fn exited(&self, event: RuntimeExitEvent) {
            self.exits.lock().unwrap().push(event);
            if let Some(sender) = self.exit_signal.lock().unwrap().take() {
                let _ = sender.send(());
            }
        }
    }

    fn collector() -> (Arc<Collector>, Arc<dyn SessionEvents>, mpsc::Receiver<()>) {
        let (sender, receiver) = mpsc::channel();
        let collector = Arc::new(Collector::default());
        *collector.exit_signal.lock().unwrap() = Some(sender);
        let events: Arc<dyn SessionEvents> = Arc::new(Arc::clone(&collector));
        (collector, events, receiver)
    }

    /// A plan for a harmless real program, so the PTY lifecycle can be exercised
    /// without either coding agent. The public API still only accepts runtime
    /// ids — this builds the plan struct directly, which the renderer cannot.
    fn plan_for(executable: &str, dir: &Path) -> LaunchPlan {
        LaunchPlan {
            project_id: "prj_1".to_string(),
            runtime_id: "claude-code".to_string(),
            runtime_name: "Test runtime".to_string(),
            runtime_version: None,
            executable: PathBuf::from(executable),
            args: Vec::new(),
            auto_mode: false,
            working_directory: dir.to_path_buf(),
            forward_environment: Vec::new(),
            config_home: None,
            gateway_environment: Vec::new(),
            plugin_environment: Vec::new(),
            plugin_mcp_config: None,
        }
    }

    /// The auto-permission answer is process-wide, so a test that changes it
    /// would otherwise be read by whatever else is planning a launch on another
    /// thread. Every test that either sets it or asserts on the arguments takes
    /// this, and puts it back to off on the way out.
    static AUTO_PERMISSION_TESTS: Mutex<()> = Mutex::new(());

    struct AutoPermission {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl AutoPermission {
        fn set(enabled: bool) -> Self {
            let guard = AUTO_PERMISSION_TESTS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            crate::agents::set_auto_permissions(enabled);
            Self { _guard: guard }
        }
    }

    impl Drop for AutoPermission {
        fn drop(&mut self) {
            crate::agents::set_auto_permissions(false);
        }
    }

    fn plan_claude_with_current_gateway(dir: &TempDir) -> LaunchPlan {
        // `plan_launch` injects connected plugins read from the process-global
        // plugins root, which other test modules republish while these run.
        // Pin an empty root for the duration of the plan — under the same lock
        // the plugin tests hold — so the argument list reflects only the
        // runtime's own flags, never a stray MCP config.
        let plugins_guard = crate::plugins::STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let plugins_root = TempDir::new("session-plugins");
        crate::plugins::publish_root(plugins_root.path());
        let plan = plan_launch(
            "prj_1",
            Some(&dir.path().to_string_lossy()),
            "claude-code",
            &|_| Some(detection(RuntimeReadiness::Ready, Some("/bin/cat"))),
            &accept_path,
            &[],
            None,
        )
        .expect("a ready runtime plans");
        drop(plugins_guard);
        plan
    }

    fn plan_claude(dir: &TempDir) -> LaunchPlan {
        let _gateway = GatewayState::publish(&[]);
        plan_claude_with_current_gateway(dir)
    }

    #[test]
    fn a_launch_resolves_only_from_trusted_ids() {
        let _auto = AutoPermission::set(false);
        let dir = TempDir::new("plan-ok");
        let plan = plan_claude(&dir);

        assert_eq!(plan.executable, PathBuf::from("/bin/cat"));
        assert!(plan.args.is_empty(), "arguments must stay empty");
        assert_eq!(plan.runtime_id, "claude-code");
    }

    /// The whole point of the setting: six panes open the way the user would
    /// have set each one by hand, without setting any of them.
    #[test]
    fn saying_yes_to_auto_opens_every_pane_in_the_agents_auto_mode() {
        let _auto = AutoPermission::set(true);
        let dir = TempDir::new("plan-auto");

        for _pane in 0..6 {
            let plan = plan_claude(&dir);
            assert_eq!(
                plan.args,
                vec!["--permission-mode".to_string(), "auto".to_string()],
                "a pane did not open in auto mode"
            );
        }
    }

    /// Auto is the vendor's named preset, never a raw bypass-permissions flag.
    /// If a manifest ever reaches for one, this fails at the launch path rather
    /// than in a review.
    #[test]
    fn auto_mode_never_reaches_a_flag_that_removes_approvals() {
        let _auto = AutoPermission::set(true);
        let dir = TempDir::new("plan-auto-denied");

        for manifest in crate::agents::manifests() {
            for argument in crate::agents::auto_launch_args(manifest.id) {
                let lowered = argument.to_ascii_lowercase();
                assert!(
                    !runtime::DENIED_LAUNCH_FLAGS
                        .iter()
                        .any(|flag| lowered == flag.to_ascii_lowercase()),
                    "{}'s auto mode passes {argument}",
                    manifest.id
                );
            }
        }

        // And the same holds for what a real plan comes out with.
        let plan = plan_claude(&dir);
        for argument in &plan.args {
            let lowered = argument.to_ascii_lowercase();
            assert!(
                !runtime::DENIED_LAUNCH_FLAGS
                    .iter()
                    .any(|flag| lowered == flag.to_ascii_lowercase()),
                "a planned launch carries {argument}"
            );
        }
    }

    /// Saying no leaves the launch exactly as it was before the setting
    /// existed, which is what makes "Ask" a real answer rather than a label.
    #[test]
    fn saying_no_to_auto_changes_nothing_about_a_launch() {
        let _auto = AutoPermission::set(false);
        let dir = TempDir::new("plan-no-auto");

        assert!(plan_claude(&dir).args.is_empty());
    }

    /// A user who set this agent's approvals themselves has answered more
    /// specifically than the global preference can, and appending ours would
    /// overrule them — the last `--permission-mode` on a command line wins.
    #[test]
    fn an_agent_configured_with_its_own_approvals_keeps_them() {
        let _auto = AutoPermission::set(true);
        let dir = TempDir::new("plan-auto-override");

        for configured in [
            vec!["--permission-mode".to_string(), "plan".to_string()],
            vec!["--permission-mode=plan".to_string()],
        ] {
            crate::agents::set_overrides(&[crate::agents::AgentOverride {
                agent_id: crate::agents::AGENT_CLAUDE_CODE.to_string(),
                args: configured.clone(),
                ..Default::default()
            }]);

            assert_eq!(
                plan_claude(&dir).args,
                configured,
                "auto mode overruled a configured permission mode"
            );
        }

        crate::agents::set_overrides(&[]);
        // And with nothing configured, auto applies again.
        assert_eq!(
            plan_claude(&dir).args,
            vec!["--permission-mode".to_string(), "auto".to_string()]
        );
    }

    /// An agent whose vendor documents no auto mode opens the way it always
    /// did. Guessing a flag for it would be inventing an interface.
    #[test]
    fn an_agent_without_an_auto_mode_is_launched_unchanged() {
        let _auto = AutoPermission::set(true);

        for runtime_id in [
            crate::agents::AGENT_CURSOR_CLI,
            crate::agents::AGENT_COPILOT_CLI,
            crate::agents::AGENT_CUSTOM,
            crate::agents::AGENT_TERMINAL,
        ] {
            assert!(
                crate::agents::auto_launch_args(runtime_id).is_empty(),
                "{runtime_id} was given an auto-mode flag nobody documented"
            );
        }
    }

    /// The gateway launch state is process-wide, so a test that publishes it
    /// would otherwise be read by whatever else is planning a launch on another
    /// thread. Every gateway test takes this, and clears the state on the way
    /// out — the same discipline as `AUTO_PERMISSION_TESTS`.
    static GATEWAY_TESTS: Mutex<()> = Mutex::new(());

    struct GatewayState {
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl GatewayState {
        fn publish(entries: &[(String, crate::agents::GatewayLaunchState)]) -> Self {
            let guard = GATEWAY_TESTS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            crate::agents::publish_gateway_launch(entries);
            Self { _guard: guard }
        }
    }

    impl Drop for GatewayState {
        fn drop(&mut self) {
            crate::agents::publish_gateway_launch(&[]);
        }
    }

    /// The whole point of the override: a launch of the agent inherits the
    /// gateway's variables — base URL, key and model — instead of the CLI's
    /// own endpoint and login.
    #[test]
    fn a_configured_gateway_is_planned_with_its_environment() {
        let dir = TempDir::new("plan-gateway");
        let _gateway = GatewayState::publish(&[(
            crate::agents::AGENT_CLAUDE_CODE.to_string(),
            crate::agents::GatewayLaunchState {
                configured: true,
                environment: vec![
                    (
                        "ANTHROPIC_BASE_URL".to_string(),
                        "https://agentrouter.org".to_string(),
                    ),
                    (
                        "ANTHROPIC_AUTH_TOKEN".to_string(),
                        "sk-test-secret".to_string(),
                    ),
                    ("ANTHROPIC_MODEL".to_string(), "claude-opus-4-8".to_string()),
                ],
            },
        )]);

        let plan = plan_claude_with_current_gateway(&dir);

        assert_eq!(
            plan.gateway_environment,
            vec![
                (
                    "ANTHROPIC_BASE_URL".to_string(),
                    "https://agentrouter.org".to_string(),
                ),
                (
                    "ANTHROPIC_AUTH_TOKEN".to_string(),
                    "sk-test-secret".to_string()
                ),
                ("ANTHROPIC_MODEL".to_string(), "claude-opus-4-8".to_string()),
            ]
        );
    }

    /// An override whose key is missing refuses to launch rather than running
    /// the CLI half-configured against a gateway it cannot authenticate to.
    #[test]
    fn an_override_without_a_saved_key_refuses_to_launch() {
        let dir = TempDir::new("plan-gateway-missing");
        let _gateway = GatewayState::publish(&[(
            crate::agents::AGENT_CLAUDE_CODE.to_string(),
            crate::agents::GatewayLaunchState {
                configured: true,
                environment: Vec::new(),
            },
        )]);

        let error = plan_launch(
            "prj_1",
            Some(&dir.path().to_string_lossy()),
            "claude-code",
            &|_| Some(detection(RuntimeReadiness::Ready, Some("/bin/cat"))),
            &accept_path,
            &[],
            None,
        )
        .unwrap_err();

        assert!(error.contains("API key is not saved"), "{error}");
    }

    #[test]
    fn an_unknown_runtime_id_cannot_launch_anything() {
        for runtime_id in ["/bin/sh", "bash", "rm", "", "claude-code-extra"] {
            let dir = TempDir::new("plan-unknown");
            let result = plan_launch(
                "prj_1",
                Some(&dir.path().to_string_lossy()),
                runtime_id,
                &|_| Some(detection(RuntimeReadiness::Ready, Some("/bin/cat"))),
                &accept_path,
                &[],
                None,
            );

            assert!(result.is_err(), "`{runtime_id}` was accepted as a runtime");
        }
    }

    #[test]
    fn a_runtime_that_is_not_ready_cannot_launch() {
        let dir = TempDir::new("plan-not-ready");
        for readiness in [
            RuntimeReadiness::InstallationRequired,
            RuntimeReadiness::AuthenticationRequired,
            RuntimeReadiness::CheckFailed,
            RuntimeReadiness::UnsupportedVersion,
        ] {
            let result = plan_launch(
                "prj_1",
                Some(&dir.path().to_string_lossy()),
                "claude-code",
                &|_| Some(detection(readiness, Some("/bin/cat"))),
                &accept_path,
                &[],
                None,
            );

            assert!(result.is_err(), "{readiness:?} was allowed to launch");
        }
    }

    #[test]
    fn a_missing_project_cannot_launch() {
        let unknown = plan_launch(
            "prj_1",
            None,
            "claude-code",
            &|_| Some(detection(RuntimeReadiness::Ready, Some("/bin/cat"))),
            &accept_path,
            &[],
            None,
        );
        let missing = plan_launch(
            "prj_1",
            Some("/definitely/not/here/proofstack"),
            "claude-code",
            &|_| Some(detection(RuntimeReadiness::Ready, Some("/bin/cat"))),
            &accept_path,
            &[],
            None,
        );

        assert!(unknown.is_err());
        assert!(missing.is_err());
    }

    #[test]
    fn a_runtime_whose_executable_vanished_cannot_launch() {
        let dir = TempDir::new("plan-gone");
        let result = plan_launch(
            "prj_1",
            Some(&dir.path().to_string_lossy()),
            "claude-code",
            &|_| {
                Some(detection(
                    RuntimeReadiness::Ready,
                    Some("/definitely/not/here/claude"),
                ))
            },
            &accept_path,
            &[],
            None,
        );

        assert!(result.is_err(), "a missing executable was launched");
    }

    #[test]
    fn the_child_environment_is_an_allowlist() {
        let parent = vec![
            ("PATH".to_string(), "/usr/bin".to_string()),
            ("HOME".to_string(), "/home/dev".to_string()),
            ("LANG".to_string(), "en_GB.UTF-8".to_string()),
            ("SSL_CERT_FILE".to_string(), "/etc/certs.pem".to_string()),
            ("HTTPS_PROXY".to_string(), "http://proxy:8080".to_string()),
            ("TERM".to_string(), "dumb".to_string()),
            ("COLORTERM".to_string(), "mono".to_string()),
            ("TERM_PROGRAM".to_string(), "Apple_Terminal".to_string()),
            ("AWS_SECRET_ACCESS_KEY".to_string(), "secret".to_string()),
            ("GITHUB_TOKEN".to_string(), "ghp_secret".to_string()),
            ("PROOFSTACK_INTERNAL".to_string(), "nope".to_string()),
        ];

        let env = child_environment(&parent, &[]);
        let has = |key: &str| env.iter().any(|(name, _)| name == key);
        let value = |key: &str| {
            env.iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value.as_str())
        };

        // Process execution, locale, TLS and proxies survive.
        assert!(has("PATH") && has("HOME") && has("LANG"));
        assert!(has("SSL_CERT_FILE") && has("HTTPS_PROXY"));
        // Everything unrelated is dropped.
        assert!(!has("AWS_SECRET_ACCESS_KEY"));
        assert!(!has("GITHUB_TOKEN"));
        assert!(!has("PROOFSTACK_INTERNAL"));
        // Terminal identity is replaced, never inherited from a host emulator.
        assert_eq!(value("TERM"), Some(TERM_VALUE));
        assert_eq!(value("COLORTERM"), Some(COLORTERM_VALUE));
        assert_eq!(value("TERM_PROGRAM"), Some(TERM_PROGRAM_VALUE));
        assert_eq!(
            value("TERM_PROGRAM_VERSION"),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(value("LANG"), Some("en_GB.UTF-8"));
    }

    /// No credential reaches an embedded CLI, whatever the surrounding shell
    /// holds. Each CLI signs in through its own stored subscription login.
    #[test]
    fn no_api_key_or_token_reaches_the_child() {
        let secrets = [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "ANTHROPIC_BASE_URL",
            "CLAUDE_CODE_OAUTH_TOKEN",
            "CLAUDE_API_KEY",
            "OPENAI_API_KEY",
            "OPENAI_ORG_ID",
            "CODEX_API_KEY",
            "CODEX_ACCESS_TOKEN",
            "AUTHORIZATION",
            "ACCESS_TOKEN",
            "REFRESH_TOKEN",
            "SESSION_TOKEN",
            "AWS_SESSION_TOKEN",
            "GH_TOKEN",
            "NPM_TOKEN",
            "PROOFSTACK_PROVIDER_KEY",
        ];
        let parent: Vec<(String, String)> = secrets
            .iter()
            .map(|key| (key.to_string(), format!("sk-secret-{key}")))
            .chain([("HOME".to_string(), "/home/dev".to_string())])
            .collect();

        let env = child_environment(&parent, &[]);

        for key in secrets {
            assert!(
                !env.iter().any(|(name, _)| name == key),
                "`{key}` was forwarded to an embedded CLI session"
            );
        }
        // And no value carried one through under a different name.
        assert!(!env.iter().any(|(_, value)| value.contains("sk-secret-")));
        assert!(env.iter().any(|(name, _)| name == "HOME"));
    }

    /// The allowlist is exhaustive by construction: no prefix or pattern rule
    /// can quietly widen it again.
    #[test]
    fn nothing_is_inherited_by_pattern() {
        let parent: Vec<(String, String)> = ["ANTHROPIC_", "CLAUDE_", "OPENAI_", "CODEX_"]
            .iter()
            .flat_map(|prefix| {
                ["API_KEY", "HOME", "TOKEN", "DEBUG", "BASE_URL"]
                    .iter()
                    .map(move |suffix| (format!("{prefix}{suffix}"), "value".to_string()))
            })
            .collect();

        let env = child_environment(&parent, &[]);
        assert!(
            env.iter().all(|(key, _)| matches!(
                key.as_str(),
                "TERM" | "COLORTERM" | "TERM_PROGRAM" | "TERM_PROGRAM_VERSION" | "LANG"
            )),
            "a namespace was inherited by prefix rather than by name: {env:?}"
        );
    }

    #[test]
    fn a_finder_launch_gets_a_utf8_locale() {
        let env = child_environment(&[("HOME".to_string(), "/home/dev".to_string())], &[]);
        assert_eq!(
            env.iter()
                .find(|(key, _)| key == "LANG")
                .map(|(_, value)| value.as_str()),
            Some(LANG_FALLBACK)
        );
    }

    #[test]
    fn terminal_sizes_are_clamped() {
        assert_eq!(clamp_size(0, 0), (MIN_COLUMNS, MIN_ROWS));
        assert_eq!(clamp_size(9_999, 9_999), (MAX_COLUMNS, MAX_ROWS));
        assert_eq!(clamp_size(120, 40), (120, 40));
    }

    #[test]
    fn a_character_split_across_reads_is_carried_over() {
        let text = "héllo→".as_bytes();
        let (complete, remainder) = split_complete_utf8(&text[..text.len() - 1]);

        assert!(!remainder.is_empty(), "a truncated char was not carried");
        assert!(std::str::from_utf8(complete).is_ok());
        // Reassembling the carry with the final byte restores the character.
        let mut joined = remainder.to_vec();
        joined.push(text[text.len() - 1]);
        assert_eq!(std::str::from_utf8(&joined).unwrap(), "→");
    }

    #[test]
    fn invalid_bytes_do_not_stall_the_stream() {
        let (complete, remainder) = split_complete_utf8(&[0xff, 0xfe, b'a']);

        assert_eq!(remainder.len(), 0, "invalid bytes were carried forever");
        assert_eq!(complete.len(), 3);
    }

    #[test]
    fn invalid_bytes_before_a_split_character_preserve_the_valid_suffix() {
        let first = [0xff, 0xe2, 0x86];
        let (complete, remainder) = split_complete_utf8(&first);

        assert_eq!(complete, &[0xff]);
        assert_eq!(remainder, &[0xe2, 0x86]);
        let mut joined = remainder.to_vec();
        joined.push(0x92);
        assert_eq!(std::str::from_utf8(&joined).unwrap(), "→");
    }

    #[test]
    fn capture_snapshots_return_only_unread_text() {
        let capture = OutputCapture {
            enabled: AtomicBool::new(true),
            ..OutputCapture::default()
        };
        capture.push("abécd");

        let (fresh, truncated, dropped, total_chars) = capture.snapshot_from(2).unwrap();
        assert_eq!(fresh, "écd");
        assert!(!truncated);
        assert_eq!(dropped, 0);
        assert_eq!(total_chars, 5);

        let (fresh, _, _, _) = capture.snapshot_from(5).unwrap();
        assert!(
            fresh.is_empty(),
            "an idle poll should not replay terminal history"
        );
    }

    #[test]
    fn terminal_replay_is_bounded_and_sequence_aware() {
        let replay = OutputReplayBuffer::default();
        replay.push("old", 1);
        replay.push(&"é".repeat(MAX_CAPTURE_BYTES), 2);

        let snapshot = replay.snapshot().unwrap();
        assert!(snapshot.truncated);
        assert!(snapshot.data.len() <= MAX_CAPTURE_BYTES);
        assert!(std::str::from_utf8(snapshot.data.as_bytes()).is_ok());
        assert_eq!(snapshot.next_sequence, 2);
    }

    #[test]
    fn terminal_replay_snapshots_never_claim_text_from_a_later_sequence() {
        let replay = Arc::new(OutputReplayBuffer::default());
        let start = Arc::new(Barrier::new(2));
        let done = Arc::new(AtomicBool::new(false));
        let writer = {
            let replay = Arc::clone(&replay);
            let start = Arc::clone(&start);
            let done = Arc::clone(&done);
            std::thread::spawn(move || {
                start.wait();
                for sequence in 0..20_000_u64 {
                    replay.push(&format!("{sequence}|"), sequence + 1);
                }
                done.store(true, Ordering::SeqCst);
            })
        };

        start.wait();
        while !done.load(Ordering::SeqCst) {
            let snapshot = replay.snapshot().unwrap();
            if snapshot.next_sequence > 0 {
                assert!(
                    snapshot
                        .data
                        .ends_with(&format!("{}|", snapshot.next_sequence - 1)),
                    "snapshot sequence advanced past the text it actually cloned"
                );
            }
        }
        writer.join().unwrap();
    }

    #[test]
    fn output_is_split_into_bounded_chunks_on_char_boundaries() {
        let text = "é".repeat(MAX_OUTPUT_CHUNK);
        let chunks = chunk_on_char_boundary(&text, MAX_OUTPUT_CHUNK);

        assert!(chunks.len() > 1, "a large payload was sent as one event");
        for chunk in &chunks {
            assert!(chunk.len() <= MAX_OUTPUT_CHUNK);
            assert!(std::str::from_utf8(chunk.as_bytes()).is_ok());
        }
        assert_eq!(chunks.concat(), text);
    }

    #[test]
    fn published_output_keeps_sequence_and_replay_aligned() {
        let (collected, events, _) = collector();
        let owner = SessionOwner {
            session_id: "s1".into(),
            project_id: "p1".into(),
            workspace_configuration_id: None,
            terminal_configuration_id: None,
        };
        let sequence = AtomicU64::new(0);
        let capture = OutputCapture {
            enabled: AtomicBool::new(true),
            ..OutputCapture::default()
        };
        let replay = OutputReplayBuffer::default();
        publish_session_output(&owner, &events, &sequence, &capture, &replay, "ab");
        publish_session_output(&owner, &events, &sequence, &capture, &replay, "cd");
        let output = collected.output.lock().unwrap();
        assert_eq!(
            output
                .iter()
                .map(|event| event.data.as_str())
                .collect::<Vec<_>>(),
            ["ab", "cd"]
        );
        assert_eq!(output[0].sequence, 0);
        assert_eq!(output[1].sequence, 1);
        let snapshot = replay.snapshot().unwrap();
        assert_eq!(snapshot.data, "abcd");
        assert_eq!(snapshot.next_sequence, 2);
    }

    #[test]
    fn a_session_starts_streams_and_exits() {
        let dir = TempDir::new("pty-echo");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, exited) = collector();

        let record = manager
            .start_session(
                &plan_for("/bin/echo", dir.path()),
                SessionRequest {
                    agent_run_id: Some("run_1".to_string()),
                    ..request()
                },
                Arc::clone(&events),
            )
            .expect("the session starts");

        assert_eq!(record.status, RuntimeSessionStatus::Running);
        assert_eq!(record.agent_run_id.as_deref(), Some("run_1"));
        assert_eq!(record.agent_role, AgentRole::Builder);

        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("the process exits");

        let exits = collected.exits.lock().unwrap();
        assert_eq!(exits.len(), 1, "the exit was emitted more than once");
        assert_eq!(exits[0].owner.session_id, record.id);
        drop(exits);

        // Sequence numbers are strictly increasing, so the pane can order them.
        // Exit can beat the coalesced last bytes by a few milliseconds, so
        // wait for the pump to flush rather than holding the event lock.
        let deadline = Instant::now() + Duration::from_secs(2);
        let (emitted, sequences, event_count) = loop {
            let output = collected.output.lock().unwrap().clone();
            let emitted: String = output.iter().map(|event| event.data.as_str()).collect();
            if !emitted.is_empty() || Instant::now() >= deadline {
                let sequences: Vec<u64> = output.iter().map(|event| event.sequence).collect();
                break (emitted, sequences, output.len());
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(sequences.windows(2).all(|pair| pair[0] < pair[1]));
        let replay = manager
            .output_replay(&record.id)
            .expect("even a non-parser session retains terminal replay");
        assert_eq!(replay.data, emitted);
        assert_eq!(replay.next_sequence, event_count as u64);
    }

    #[test]
    fn a_headless_pipe_session_closes_stdin_after_prompt_launch() {
        let dir = TempDir::new("pipe-eof");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, exited) = collector();
        let mut plan = plan_for("/bin/sh", dir.path());
        plan.args = vec![
            "-c".to_string(),
            "if read line; then exit 9; else printf eof; fi".to_string(),
        ];

        manager
            .start_session(
                &plan,
                SessionRequest {
                    transport: SessionTransport::Pipes,
                    capture_output: true,
                    accepts_input: false,
                    ..request()
                },
                events,
            )
            .expect("the headless session starts");

        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("the child exits after stdin closes");
        // The exit event and the child's last write each travel their own
        // reader thread; under a full suite's load the exit can outpace the
        // final output event. Wait briefly for the bytes the child really
        // printed instead of asserting on whatever has landed at the instant
        // of exit. The child is gone, so the wait is bounded either way.
        let mut output = String::new();
        for _ in 0..1_000 {
            output = collected
                .output
                .lock()
                .unwrap()
                .iter()
                .map(|event| event.data.as_str())
                .collect();
            if !output.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(output, "eof");
    }

    #[test]
    fn extra_environment_reaches_the_child_only_inside_proofstacks_namespace() {
        let dir = TempDir::new("pty-env");
        let manager = Arc::new(SessionManager::default());

        // Outside the namespace: refused before anything is spawned.
        let (_, events, _) = collector();
        let refused = manager.start_session(
            &plan_for("/bin/echo", dir.path()),
            SessionRequest {
                extra_environment: vec![("PATH".to_string(), "/tmp".to_string())],
                ..request()
            },
            events,
        );
        assert!(
            refused.is_err(),
            "a non-PROOFSTACK variable must be refused"
        );

        // Inside it: the child really sees the value.
        let (collected, events, exited) = collector();
        let mut plan = plan_for("/usr/bin/printenv", dir.path());
        plan.args = vec!["PROOFSTACK_PORT".to_string()];
        manager
            .start_session(
                &plan,
                SessionRequest {
                    extra_environment: vec![("PROOFSTACK_PORT".to_string(), "4321".to_string())],
                    ..request()
                },
                events,
            )
            .expect("the session starts");
        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("the process exits");
        let output: String = collected
            .output
            .lock()
            .unwrap()
            .iter()
            .map(|event| event.data.as_str())
            .collect();
        assert!(output.contains("4321"), "printenv saw: {output:?}");
    }

    #[test]
    fn a_terminal_record_cannot_be_resurrected_by_late_startup() {
        let dir = TempDir::new("pty-fast-exit");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, exited) = collector();
        let record = manager
            .start_session(
                &plan_for("/bin/echo", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .expect("the short process starts");
        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("the short process exits");

        let terminal = manager.get_session(&record.id).unwrap().status;
        assert!(terminal.is_terminal());
        let event_count = collected.status.lock().unwrap().len();
        manager.set_status(
            &record.id,
            RuntimeSessionStatus::Running,
            "late startup",
            &events,
        );

        assert_eq!(manager.get_session(&record.id).unwrap().status, terminal);
        assert_eq!(collected.status.lock().unwrap().len(), event_count);
        assert_eq!(manager.live_count(), 0);
    }

    #[test]
    fn input_reaches_the_session_and_a_stopped_session_refuses_it() {
        let dir = TempDir::new("pty-cat");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, exited) = collector();

        let record = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .expect("the session starts");

        manager
            .write_input(&record.id, b"proofstack\n")
            .expect("input is accepted while running");

        // The PTY echoes what was typed.
        let mut seen = false;
        for _ in 0..100 {
            if collected
                .output
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.data.contains("proofstack"))
            {
                seen = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen, "input never reached the session");

        manager
            .resize_session(&record.id, 120, 40)
            .expect("a running session resizes");
        assert_eq!(
            manager.get_session(&record.id).unwrap().terminal_columns,
            120
        );

        manager.stop_session(&record.id, &events).expect("it stops");
        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("the process exits after stop");

        let stopped = manager.get_session(&record.id).unwrap();
        assert_eq!(stopped.status, RuntimeSessionStatus::Stopped);
        assert!(stopped.completed_at.is_some());
        assert!(manager.write_input(&record.id, b"more").is_err());
        assert!(manager.resize_session(&record.id, 100, 30).is_ok());
    }

    /// The bug this exists to keep fixed: a pasted prompt is not a keystroke.
    ///
    /// A long prompt on the clipboard reaches the terminal as one `onData`
    /// call of tens of kilobytes. It used to be measured against the dispatch
    /// chunk size, refused, and dropped without a word — so pasting a prompt
    /// into a pane did nothing at all. Many short lines rather than one long
    /// one because `/bin/cat` leaves the PTY in canonical mode, where a line
    /// past the line-discipline's own buffer is discarded by the kernel; the
    /// CLIs this ships for run raw, and the size being proved here is the
    /// message's, not the line's.
    #[test]
    fn a_pasted_prompt_reaches_the_session_whole() {
        let dir = TempDir::new("pty-paste");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, _exited) = collector();

        let record = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .expect("the session starts");

        let mut paste = String::new();
        for line in 0..1_500 {
            paste.push_str(&format!("line {line:04} of a pasted prompt\n"));
        }
        paste.push_str("proofstack-paste-tail\n");
        assert!(
            paste.len() > MAX_INPUT_BYTES * 8,
            "the paste has to be past the old refusal to prove anything"
        );

        manager
            .write_input(&record.id, paste.as_bytes())
            .expect("a paste is accepted whole");

        // The tail is what matters: the PTY echoes what it read, so seeing the
        // last line back means every line before it was read too.
        let mut seen = false;
        for _ in 0..250 {
            let echoed: String = collected
                .output
                .lock()
                .unwrap()
                .iter()
                .map(|event| event.data.as_str())
                .collect();
            if echoed.contains("proofstack-paste-tail") {
                seen = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(seen, "the end of the paste never reached the session");

        manager.stop_session(&record.id, &events).expect("it stops");
    }

    #[test]
    fn unknown_and_oversized_input_is_refused() {
        let manager = Arc::new(SessionManager::default());

        assert!(manager.write_input("ses_nope", b"hello").is_err());
        assert!(manager.resize_session("ses_nope", 80, 24).is_err());
        assert!(manager
            .write_input("ses_nope", &vec![b'x'; MAX_MESSAGE_BYTES + 1])
            .is_err());

        // Stopping is the exception, and deliberately so: a session the manager
        // has no record of has nothing left to signal, which is the *most*
        // confirmed a stop can be rather than a failure. Treating it as an
        // error made Restart refuse for every agent of every run restored after
        // an app relaunch — when the session table is empty by definition and
        // the saved ids all name processes that are already gone.
        assert!(manager.stop_session("ses_nope", &noop_events()).is_ok());
    }

    fn noop_events() -> Arc<dyn SessionEvents> {
        let (collector, events, _receiver) = collector();
        drop(collector);
        events
    }

    #[test]
    fn input_cannot_cross_into_another_session() {
        let dir = TempDir::new("pty-cross");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, exited) = collector();

        let record = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .expect("the session starts");

        // A neighbouring id must not reach this session's writer.
        assert!(manager
            .write_input(&format!("{}x", record.id), b"hi")
            .is_err());
        assert!(manager.write_input("ses_other", b"hi").is_err());

        manager.stop_session(&record.id, &events).unwrap();
        let _ = exited.recv_timeout(Duration::from_secs(10));
    }

    /// The guarantee this milestone replaces. Two panes of one workspace hold
    /// two independent processes at the same time.
    #[test]
    fn two_sessions_run_at_the_same_time() {
        let dir = TempDir::new("pty-two");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        let first = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 2),
                Arc::clone(&events),
            )
            .expect("the first session starts");
        let second = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_2", 2),
                Arc::clone(&events),
            )
            .expect("the second session starts");

        assert_ne!(first.id, second.id);
        assert_eq!(manager.live_count(), 2);
        assert_eq!(manager.live_in_workspace("wsc_1").len(), 2);

        // Each pane finds its own session, not "the" running one.
        assert_eq!(
            manager.session_for_terminal("trm_1").map(|s| s.id),
            Some(first.id.clone())
        );
        assert_eq!(
            manager.session_for_terminal("trm_2").map(|s| s.id),
            Some(second.id.clone())
        );

        manager.stop_sessions(&[first.id, second.id], &events);
        assert_eq!(manager.live_count(), 0);
        let finished = manager.sessions_in_workspace("wsc_1");
        assert_eq!(
            finished.len(),
            2,
            "finished panes lost their scrollback owner"
        );
        assert!(finished.iter().all(|record| !record.status.is_live()));
    }

    #[test]
    fn one_pane_may_not_hold_two_sessions() {
        let dir = TempDir::new("pty-dup");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        let first = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .expect("the first session starts");

        let duplicate = manager.start_session(
            &plan,
            pane_request("wsc_1", "trm_1", 4),
            Arc::clone(&events),
        );
        assert!(duplicate.is_err(), "one pane was given two processes");
        assert!(duplicate
            .unwrap_err()
            .contains("already has a running session"));
        assert_eq!(
            manager.live_count(),
            1,
            "the rejected launch left a slot used"
        );

        // A different pane is still free to start.
        manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_2", 4),
                Arc::clone(&events),
            )
            .expect("a different pane starts");

        manager.stop_workspace_sessions("wsc_1", &events);
        assert_eq!(manager.live_count(), 0);
        let _ = first;
    }

    #[test]
    fn restarting_a_pane_prunes_its_obsolete_replay_record() {
        let dir = TempDir::new("pty-replay-restart");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());
        let first = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 2),
                Arc::clone(&events),
            )
            .unwrap();
        manager.stop_session(&first.id, &events).unwrap();
        assert_eq!(manager.sessions_in_workspace("wsc_1").len(), 1);

        let second = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 2),
                Arc::clone(&events),
            )
            .unwrap();
        let retained = manager.sessions_in_workspace("wsc_1");
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].id, second.id);
        assert!(manager.get_session(&first.id).is_none());
        manager.stop_session(&second.id, &events).unwrap();
    }

    #[test]
    fn rollback_forgets_only_stopped_pane_sessions() {
        let dir = TempDir::new("pty-replay-rollback");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());
        let pane = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .unwrap();
        let manager_brain = manager
            .start_session(&plan, request(), Arc::clone(&events))
            .unwrap();

        assert_eq!(manager.forget_sessions(std::slice::from_ref(&pane.id)), 0);
        assert!(
            manager.get_session(&pane.id).is_some(),
            "a live pane was erased"
        );

        // `Stopping` remains a live state until the waiter has reaped the
        // process and recorded Stopped. Rollback may never erase it early.
        manager
            .sessions
            .lock()
            .unwrap()
            .get_mut(&pane.id)
            .unwrap()
            .record
            .status = RuntimeSessionStatus::Stopping;
        assert_eq!(manager.forget_sessions(std::slice::from_ref(&pane.id)), 0);
        assert!(manager.get_session(&pane.id).unwrap().status.is_live());

        manager.stop_sessions(&[pane.id.clone(), manager_brain.id.clone()], &events);
        assert_eq!(
            manager.forget_sessions(&[pane.id.clone(), manager_brain.id.clone()]),
            1,
        );
        assert!(manager.get_session(&pane.id).is_none());
        assert!(
            manager.get_session(&manager_brain.id).is_some(),
            "pane-less Manager parser output was erased",
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_stop_asked_for_during_startup_is_recorded_as_stopped_not_failed() {
        // `Stopping` is a live state, so the terminal-to-live guard does not
        // cover it. A stop landing between the placeholder entering the table
        // and startup publishing Running used to be overwritten by that
        // Running — and the signalled child was then reaped as a *failure*,
        // turning the operator's own Stop into a red "needs recovery".
        let dir = TempDir::new("pty-stop-during-start");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let mut stubborn = plan_for("/bin/sh", dir.path());
        stubborn.args = vec![
            "-c".to_string(),
            "trap '' TERM; while :; do read line; done".to_string(),
        ];
        let record = manager
            .start_session(
                &stubborn,
                pane_request("wsc_1", "trm_1", 2),
                Arc::clone(&events),
            )
            .unwrap();

        manager
            .sessions
            .lock()
            .unwrap()
            .get_mut(&record.id)
            .unwrap()
            .record
            .status = RuntimeSessionStatus::Stopping;
        manager.set_status(&record.id, RuntimeSessionStatus::Running, "late", &events);
        assert_eq!(
            manager.get_session(&record.id).unwrap().status,
            RuntimeSessionStatus::Stopping,
            "a late startup status resurrected a session that was being stopped"
        );

        manager.stop_session(&record.id, &events).unwrap();
        assert_eq!(
            manager.get_session(&record.id).unwrap().status,
            RuntimeSessionStatus::Stopped,
            "a deliberate stop was recorded as something other than Stopped"
        );
    }

    /// True when a pid exists at all, whether or not it has been reaped.
    #[cfg(unix)]
    fn process_alive(pid: u32) -> bool {
        // SAFETY: signal 0 performs the permission and existence check only.
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    /// A coding agent is a supervisor: it runs the test suite, a dev server, a
    /// language server. Stopping the session has to take those with it, or the
    /// pane closes and the work carries on holding the project folder.
    #[cfg(unix)]
    #[test]
    fn stopping_a_session_kills_what_the_agent_itself_started() {
        let dir = TempDir::new("pty-stop-tree");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();

        // A parent that ignores TERM, and a grandchild that outlives it unless
        // the whole group is signalled. The grandchild prints its own pid.
        let mut supervisor = plan_for("/bin/sh", dir.path());
        supervisor.args = vec![
            "-c".to_string(),
            "trap '' TERM; sleep 120 & echo $!; while :; do sleep 1; done".to_string(),
        ];
        let record = manager
            .start_session(
                &supervisor,
                pane_request("wsc_tree", "trm_tree", 2),
                Arc::clone(&events),
            )
            .unwrap();

        // The first line of output is the grandchild's pid.
        let child_pid = (0..200)
            .find_map(|_| {
                let replay = manager.output_replay(&record.id)?;
                replay
                    .data
                    .lines()
                    .find_map(|line| line.trim().parse::<u32>().ok())
                    .or_else(|| {
                        std::thread::sleep(Duration::from_millis(25));
                        None
                    })
            })
            .expect("the supervisor announced the process it started");
        assert!(process_alive(child_pid));

        manager.stop_session(&record.id, &events).unwrap();

        // The group signal has to have reached it. Reaping is the kernel's own
        // bookkeeping and is not instantaneous, so this waits rather than
        // asserting on the first read.
        let died = (0..80).any(|_| {
            if !process_alive(child_pid) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
            false
        });
        assert!(
            died,
            "pid {child_pid} outlived the session that started it: stopping a pane left work running"
        );
    }

    /// Interrupting is not stopping: the work ends, the session stays.
    #[cfg(unix)]
    #[test]
    fn interrupting_a_session_ends_its_work_and_leaves_it_running() {
        let dir = TempDir::new("pty-interrupt");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, _exited) = collector();

        let mut shell = plan_for("/bin/sh", dir.path());
        shell.args = vec![
            "-c".to_string(),
            // `read` is a builtin, so there is no foreground child for the
            // signal to kill — which is what lets the shell run its own handler
            // and carry on, the way a coding CLI does when you press Ctrl-C.
            // READY is printed once the handler is installed: interrupting
            // before that point is the default action, which is to die.
            "trap 'echo INTERRUPTED' INT; echo READY; while :; do read line; done".to_string(),
        ];
        let record = manager
            .start_session(
                &shell,
                pane_request("wsc_int", "trm_int", 2),
                Arc::clone(&events),
            )
            .unwrap();

        let saw = |marker: &str| {
            collected
                .output
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.data.contains(marker))
        };
        let wait_for = |marker: &str| {
            (0..200).any(|_| {
                if saw(marker) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(25));
                false
            })
        };

        assert!(wait_for("READY"), "the session never started its handler");

        // A session that refuses typed input still interrupts: stopping work is
        // not typing into it, and the one session that refuses input — the
        // Manager Brain — is exactly the one worth being able to stop.
        manager
            .sessions
            .lock()
            .unwrap()
            .get_mut(&record.id)
            .unwrap()
            .accepts_input = false;

        manager.interrupt_session(&record.id).unwrap();

        assert!(
            wait_for("INTERRUPTED"),
            "the interrupt never reached the process"
        );
        assert_eq!(
            manager.get_session(&record.id).unwrap().status,
            RuntimeSessionStatus::Running,
            "interrupting ended the session instead of its work"
        );

        manager.stop_session(&record.id, &events).unwrap();
    }

    #[test]
    fn a_session_that_is_not_running_cannot_be_interrupted() {
        let manager = Arc::new(SessionManager::default());

        assert!(manager.interrupt_session("ses_nothing").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn stopping_a_workspace_also_stops_its_pane_less_manager_session() {
        // `live_in_workspace` is the pane view and deliberately omits the
        // terminal-less Manager. Deriving Stop-all from it left the Manager's
        // PTY running and holding one of the sixteen global slots, with nothing
        // in the UI able to reach it.
        let dir = TempDir::new("pty-stop-all-manager");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());
        let pane = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .unwrap();
        let brain = manager
            .start_session(
                &plan,
                SessionRequest {
                    workspace_configuration_id: Some("wsc_1".to_string()),
                    terminal_configuration_id: None,
                    ..request()
                },
                Arc::clone(&events),
            )
            .unwrap();

        assert_eq!(manager.live_in_workspace("wsc_1").len(), 1);
        assert_eq!(manager.live_session_ids_owned_by("wsc_1").len(), 2);

        let stopped = manager.stop_workspace_sessions("wsc_1", &events);
        assert!(stopped.contains(&brain.id), "the Manager was left running");
        assert!(stopped.contains(&pane.id));
        assert_eq!(manager.live_count(), 0);
    }

    #[test]
    fn deleting_a_workspace_never_forgets_a_process_that_is_still_running() {
        let dir = TempDir::new("pty-forget-workspace");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());
        let pane = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .unwrap();
        // A pane-less Manager session can start after deletion has taken its
        // snapshot of what to stop. Dropping its record would have left the
        // process running with nothing able to name it, so it is kept until its
        // own launch path rolls it back.
        let late = manager
            .start_session(&plan, request(), Arc::clone(&events))
            .unwrap();

        assert_eq!(manager.forget_workspace_sessions("wsc_1"), 0);
        assert!(
            manager.get_session(&pane.id).is_some(),
            "a live pane was erased by its workspace being deleted"
        );

        manager.stop_sessions(std::slice::from_ref(&pane.id), &events);
        assert_eq!(manager.forget_workspace_sessions("wsc_1"), 1);
        assert!(manager.get_session(&pane.id).is_none());

        // A different workspace's session is untouched either way.
        assert!(manager.get_session(&late.id).is_some());
        manager.stop_sessions(std::slice::from_ref(&late.id), &events);
    }

    #[test]
    fn the_workspace_limit_and_the_hard_cap_are_both_enforced() {
        let dir = TempDir::new("pty-cap");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        // A policy above the hard cap is refused outright, not clamped.
        assert!(manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_x", machine_session_capacity() + 1),
                Arc::clone(&events)
            )
            .is_err());
        assert_eq!(manager.live_count(), 0);

        // A workspace limit below the cap stops its own panes.
        for index in 0..2 {
            manager
                .start_session(
                    &plan,
                    pane_request("wsc_1", &format!("trm_{index}"), 2),
                    Arc::clone(&events),
                )
                .expect("within the workspace limit");
        }
        let refused = manager.start_session(
            &plan,
            pane_request("wsc_1", "trm_2", 2),
            Arc::clone(&events),
        );
        assert_eq!(refused.unwrap_err(), "Workspace session limit reached.");

        manager.stop_workspace_sessions("wsc_1", &events);
        assert_eq!(manager.live_count(), 0);
    }

    #[test]
    fn a_pane_less_manager_uses_global_capacity_but_not_the_workspace_pane_limit() {
        let dir = TempDir::new("pty-manager-cap");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());
        let brain = manager
            .start_session(
                &plan,
                SessionRequest {
                    workspace_configuration_id: Some("wsc_1".to_string()),
                    terminal_configuration_id: None,
                    maximum_concurrent: machine_session_capacity(),
                    accepts_input: false,
                    ..SessionRequest::default()
                },
                Arc::clone(&events),
            )
            .expect("the Manager Brain starts");

        let pane = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 1),
                Arc::clone(&events),
            )
            .expect("the only pane slot remains available");
        assert_eq!(manager.live_in_workspace("wsc_1").len(), 1);
        assert_eq!(
            manager.live_count(),
            2,
            "the Brain vanished from the global count"
        );
        assert_eq!(
            manager
                .start_session(
                    &plan,
                    pane_request("wsc_1", "trm_2", 1),
                    Arc::clone(&events),
                )
                .unwrap_err(),
            "Workspace session limit reached."
        );

        let stopped = manager.stop_sessions(&[brain.id.clone(), pane.id.clone()], &events);
        assert_eq!(stopped.len(), 2);
        assert_eq!(manager.live_count(), 0);
    }

    #[test]
    fn eight_sessions_run_together_and_a_ninth_is_refused() {
        let dir = TempDir::new("pty-eight");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        for index in 0..machine_session_capacity() {
            manager
                .start_session(
                    &plan,
                    pane_request("wsc_1", &format!("trm_{index}"), machine_session_capacity()),
                    Arc::clone(&events),
                )
                .unwrap_or_else(|error| panic!("session {index} did not start: {error}"));
        }
        assert_eq!(manager.live_count(), machine_session_capacity() as usize);

        let ninth = manager.start_session(
            &plan,
            pane_request("wsc_1", "trm_ninth", machine_session_capacity()),
            Arc::clone(&events),
        );
        assert!(ninth.is_err(), "the hard cap was exceeded");

        // Stopping eight shares one grace period rather than queueing each.
        let started = std::time::Instant::now();
        manager.stop_workspace_sessions("wsc_1", &events);
        assert_eq!(manager.live_count(), 0);
        assert!(
            started.elapsed() < GRACEFUL_STOP * 2,
            "stop-all waited per session instead of together"
        );
    }

    #[test]
    fn stopping_one_session_leaves_the_others_running() {
        let dir = TempDir::new("pty-isolated-stop");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        let ids: Vec<String> = (0..3)
            .map(|index| {
                manager
                    .start_session(
                        &plan,
                        pane_request("wsc_1", &format!("trm_{index}"), 4),
                        Arc::clone(&events),
                    )
                    .expect("the session starts")
                    .id
            })
            .collect();

        manager.stop_session(&ids[1], &events).unwrap();

        assert_eq!(manager.live_count(), 2, "stopping one stopped others");
        assert!(manager.get_session(&ids[0]).unwrap().status.is_live());
        assert!(manager.get_session(&ids[2]).unwrap().status.is_live());
        assert!(!manager.get_session(&ids[1]).unwrap().status.is_live());

        // The stopped pane is free to start again with a new session id.
        let restarted = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .expect("the pane restarts");
        assert_ne!(restarted.id, ids[1], "a restart reused the old session id");

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    #[cfg(unix)]
    #[test]
    fn a_forced_stop_returns_only_after_the_record_is_terminal_and_restartable() {
        let dir = TempDir::new("pty-forced-stop");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, _exited) = collector();
        let mut stubborn = plan_for("/bin/sh", dir.path());
        stubborn.args = vec![
            "-c".to_string(),
            "trap '' TERM; printf 'ready\\n'; while :; do read line; done".to_string(),
        ];
        let record = manager
            .start_session(
                &stubborn,
                pane_request("wsc_1", "trm_1", 1),
                Arc::clone(&events),
            )
            .expect("the stubborn child starts");

        for _ in 0..100 {
            if collected
                .output
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.data.contains("ready"))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            collected
                .output
                .lock()
                .unwrap()
                .iter()
                .any(|event| event.data.contains("ready")),
            "the TERM trap was not installed before the stop"
        );

        manager.stop_session(&record.id, &events).unwrap();
        assert_eq!(
            manager.get_session(&record.id).unwrap().status,
            RuntimeSessionStatus::Stopped
        );
        assert_eq!(manager.live_count(), 0);

        let restarted = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                pane_request("wsc_1", "trm_1", 1),
                Arc::clone(&events),
            )
            .expect("the same pane restarts immediately after stop returns");
        manager.stop_session(&restarted.id, &events).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_pane_restarted_over_and_over_never_ends_up_live_after_it_has_ended() {
        // The race this covers: a child that exits before `start_session`
        // finishes publishing Running. The waiter records Completed first, the
        // startup path then writes Running over it, and the pane is a record
        // claiming to be alive over a process that no longer exists — which
        // holds a slot in both capacity counts and can never be stopped.
        let dir = TempDir::new("pty-fast-exit-stress");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let mut immediate = plan_for("/bin/sh", dir.path());
        immediate.args = vec!["-c".to_string(), "exit 0".to_string()];

        for round in 0..24 {
            let record = manager
                .start_session(
                    &immediate,
                    pane_request("wsc_stress", "trm_stress", 1),
                    Arc::clone(&events),
                )
                .unwrap_or_else(|error| panic!("round {round} refused: {error}"));

            // The pane is reusable the moment stop returns, whether the child
            // was already gone or had to be signalled.
            manager.stop_session(&record.id, &events).unwrap();
            let after = manager.get_session(&record.id).unwrap();
            assert!(
                after.status.is_terminal(),
                "round {round} left {:?} behind",
                after.status
            );
            assert_eq!(manager.live_count(), 0, "round {round} leaked a live slot");
            assert_eq!(
                manager.forget_sessions(std::slice::from_ref(&record.id)),
                1,
                "round {round} could not release its confirmed-terminal record"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn stopping_a_workspace_from_several_threads_at_once_stops_it_exactly_once() {
        // Stop and delete can arrive together, and both stop the same panes.
        // Every caller must see terminal records and none may observe a
        // half-stopped one, however the two interleave.
        let dir = TempDir::new("pty-concurrent-stop");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let mut stubborn = plan_for("/bin/sh", dir.path());
        stubborn.args = vec![
            "-c".to_string(),
            "trap '' TERM; while :; do read line; done".to_string(),
        ];

        let mut ids = Vec::new();
        for index in 0..3 {
            ids.push(
                manager
                    .start_session(
                        &stubborn,
                        pane_request("wsc_race", &format!("trm_{index}"), 4),
                        Arc::clone(&events),
                    )
                    .unwrap()
                    .id,
            );
        }

        let threads: Vec<_> = (0..4)
            .map(|_| {
                let manager = Arc::clone(&manager);
                let events = Arc::clone(&events);
                let ids = ids.clone();
                std::thread::spawn(move || manager.stop_sessions(&ids, &events))
            })
            .collect();
        for thread in threads {
            let confirmed = thread.join().expect("a stopper panicked");
            assert_eq!(
                confirmed.len(),
                ids.len(),
                "a concurrent stop returned before every pane was terminal"
            );
        }

        assert_eq!(manager.live_count(), 0);
        for id in &ids {
            assert!(manager.get_session(id).unwrap().status.is_terminal());
        }
    }

    #[test]
    fn one_natural_exit_leaves_the_other_sessions_running() {
        let dir = TempDir::new("pty-one-exits");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, exited) = collector();

        let long_lived = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                pane_request("wsc_1", "trm_keep", 4),
                Arc::clone(&events),
            )
            .expect("the long-lived session starts");
        manager
            .start_session(
                &plan_for("/bin/echo", dir.path()),
                pane_request("wsc_1", "trm_exits", 4),
                Arc::clone(&events),
            )
            .expect("the short-lived session starts");

        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("the short-lived process exits");

        assert!(
            manager
                .get_session(&long_lived.id)
                .unwrap()
                .status
                .is_live(),
            "a neighbour's exit ended this session"
        );
        assert_eq!(manager.live_count(), 1);

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    /// Two panes, two streams. Bytes typed into one must not reach the other,
    /// and each session numbers its own output from zero.
    #[test]
    fn input_and_output_never_cross_between_sessions() {
        let dir = TempDir::new("pty-routing");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        let first = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .expect("the first session starts");
        let second = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_2", 4),
                Arc::clone(&events),
            )
            .expect("the second session starts");

        manager.write_input(&first.id, b"alpha\n").unwrap();
        manager.write_input(&second.id, b"beta\n").unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let seen: Vec<(String, String)> = collected
                .output
                .lock()
                .unwrap()
                .iter()
                .map(|event| (event.owner.session_id.clone(), event.data.clone()))
                .collect();

            let first_text: String = seen
                .iter()
                .filter(|(id, _)| *id == first.id)
                .map(|(_, data)| data.as_str())
                .collect();
            let second_text: String = seen
                .iter()
                .filter(|(id, _)| *id == second.id)
                .map(|(_, data)| data.as_str())
                .collect();

            if first_text.contains("alpha") && second_text.contains("beta") {
                assert!(!first_text.contains("beta"), "session two's input leaked");
                assert!(!second_text.contains("alpha"), "session one's input leaked");
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the echoes never arrived: {first_text:?} / {second_text:?}"
            );
            std::thread::sleep(Duration::from_millis(25));
        }

        // Every event names the pane it belongs to, so the renderer never has
        // to guess which terminal it came from.
        let output = collected.output.lock().unwrap();
        for event in output.iter() {
            let expected = if event.owner.session_id == first.id {
                "trm_1"
            } else {
                "trm_2"
            };
            assert_eq!(
                event.owner.terminal_configuration_id.as_deref(),
                Some(expected)
            );
            assert_eq!(
                event.owner.workspace_configuration_id.as_deref(),
                Some("wsc_1")
            );
        }
        drop(output);

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    #[test]
    fn resizing_one_session_leaves_the_others_alone() {
        let dir = TempDir::new("pty-resize");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        let first = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .expect("the first session starts");
        let second = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_2", 4),
                Arc::clone(&events),
            )
            .expect("the second session starts");

        manager.resize_session(&first.id, 120, 40).unwrap();

        let first = manager.get_session(&first.id).unwrap();
        let second = manager.get_session(&second.id).unwrap();
        assert_eq!((first.terminal_columns, first.terminal_rows), (120, 40));
        assert_eq!((second.terminal_columns, second.terminal_rows), (80, 24));

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    /// Two different runtimes, at the same time — the point of the milestone.
    #[test]
    fn different_runtimes_run_concurrently() {
        let dir = TempDir::new("pty-mixed");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();

        let mut claude = plan_for("/bin/cat", dir.path());
        claude.runtime_id = runtime::RUNTIME_CLAUDE_CODE.to_string();
        claude.runtime_name = "Claude Code".to_string();
        let mut codex = plan_for("/bin/cat", dir.path());
        codex.runtime_id = runtime::RUNTIME_CODEX_CLI.to_string();
        codex.runtime_name = "Codex CLI".to_string();

        let first = manager
            .start_session(
                &claude,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .expect("Claude Code starts");
        let second = manager
            .start_session(
                &codex,
                pane_request("wsc_1", "trm_2", 4),
                Arc::clone(&events),
            )
            .expect("Codex CLI starts");
        // And the same runtime may back several panes.
        let third = manager
            .start_session(
                &claude,
                pane_request("wsc_1", "trm_3", 4),
                Arc::clone(&events),
            )
            .expect("a second Claude Code session starts");

        assert_eq!(manager.live_count(), 3);
        assert_eq!(first.runtime_id, runtime::RUNTIME_CLAUDE_CODE);
        assert_eq!(second.runtime_id, runtime::RUNTIME_CODEX_CLI);
        assert_eq!(third.runtime_id, runtime::RUNTIME_CLAUDE_CODE);

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    /// One workspace's Stop all must not reach into another workspace.
    #[test]
    fn stopping_a_workspace_leaves_other_workspaces_alone() {
        let dir = TempDir::new("pty-workspaces");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events),
            )
            .expect("workspace one starts");
        let other = manager
            .start_session(
                &plan,
                pane_request("wsc_2", "trm_9", 4),
                Arc::clone(&events),
            )
            .expect("workspace two starts");

        manager.stop_workspace_sessions("wsc_1", &events);

        assert_eq!(manager.live_in_workspace("wsc_1").len(), 0);
        assert_eq!(manager.live_in_workspace("wsc_2").len(), 1);
        assert!(manager.get_session(&other.id).unwrap().status.is_live());

        manager.stop_workspace_sessions("wsc_2", &events);
    }

    /// A workspace can now be left while its sessions run, so the only handle
    /// on those processes is the workspace itself. Deleting it has to take them
    /// with it, and only its own.
    #[test]
    fn deleting_a_workspace_stops_its_sessions_and_no_others() {
        let dir = TempDir::new("pty-delete");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        for index in 0..2 {
            manager
                .start_session(
                    &plan,
                    pane_request("wsc_doomed", &format!("trm_{index}"), 4),
                    Arc::clone(&events),
                )
                .expect("the doomed workspace starts");
        }
        let survivor = manager
            .start_session(
                &plan,
                pane_request("wsc_keep", "trm_9", 4),
                Arc::clone(&events),
            )
            .expect("the other workspace starts");

        // What `delete_workspace_configuration` does before removing the record.
        manager.stop_workspace_sessions("wsc_doomed", &events);

        assert_eq!(manager.live_in_workspace("wsc_doomed").len(), 0);
        assert_eq!(manager.live_in_workspace("wsc_keep").len(), 1);
        assert!(manager.get_session(&survivor.id).unwrap().status.is_live());

        manager.stop_workspace_sessions("wsc_keep", &events);
    }

    /// The Manager Brain is the one session nothing may ever be written to.
    #[test]
    fn a_session_that_refuses_input_refuses_it_even_when_running() {
        let dir = TempDir::new("pty-no-input");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());

        let record = manager
            .start_session(
                &plan,
                SessionRequest {
                    accepts_input: false,
                    ..pane_request("wsc_1", "trm_1", 4)
                },
                Arc::clone(&events),
            )
            .expect("a planning session starts");

        let refused = manager.write_input(&record.id, b"hello");
        assert_eq!(
            refused.unwrap_err(),
            "That session does not accept input.",
            "a planning session was written to"
        );

        // An ordinary pane still takes input, so the rule is about this session
        // rather than about writes in general.
        let worker = manager
            .start_session(
                &plan,
                pane_request("wsc_1", "trm_2", 4),
                Arc::clone(&events),
            )
            .expect("a worker starts");
        assert!(manager.write_input(&worker.id, b"hello").is_ok());

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    #[test]
    fn a_failed_start_leaves_no_session_behind() {
        let dir = TempDir::new("pty-fail");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();

        let result = manager.start_session(
            &plan_for("/definitely/not/here/runtime", dir.path()),
            pane_request("wsc_1", "trm_1", 4),
            Arc::clone(&events),
        );

        assert!(result.is_err());
        assert!(
            manager.list_sessions().is_empty(),
            "a dead session was kept"
        );
        assert_eq!(manager.live_count(), 0, "a reserved slot leaked");

        // The pane is not poisoned by its failed start: it may try again.
        assert!(manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                pane_request("wsc_1", "trm_1", 4),
                Arc::clone(&events)
            )
            .is_ok());
        manager.stop_workspace_sessions("wsc_1", &events);
    }

    /// One pane failing to start must not take its neighbours with it.
    #[test]
    fn a_failed_start_leaves_the_other_panes_running() {
        let dir = TempDir::new("pty-partial");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();

        let healthy = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                pane_request("wsc_1", "trm_ok", 4),
                Arc::clone(&events),
            )
            .expect("the healthy session starts");

        assert!(manager
            .start_session(
                &plan_for("/definitely/not/here/runtime", dir.path()),
                pane_request("wsc_1", "trm_bad", 4),
                Arc::clone(&events)
            )
            .is_err());

        assert_eq!(manager.live_count(), 1, "a failure stopped a healthy pane");
        assert!(manager.get_session(&healthy.id).unwrap().status.is_live());

        manager.stop_workspace_sessions("wsc_1", &events);
    }

    #[test]
    fn a_process_that_exits_on_its_own_is_not_reported_as_stopped() {
        let dir = TempDir::new("pty-natural");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, exited) = collector();

        let record = manager
            .start_session(
                &plan_for("/bin/echo", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .unwrap();

        exited.recv_timeout(Duration::from_secs(10)).unwrap();
        let finished = manager.get_session(&record.id).unwrap();

        assert_eq!(finished.status, RuntimeSessionStatus::Completed);
        assert_eq!(finished.exit_code, Some(0));
        assert!(!manager.live_count() > 0);
    }

    #[test]
    fn stopping_a_session_that_ignores_a_graceful_request_still_ends_it() {
        // `cat` with no input sits forever; SIGTERM ends it, and if a future
        // runtime trapped the signal the bounded force-kill would.
        let dir = TempDir::new("pty-force");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, exited) = collector();

        let record = manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .unwrap();

        manager.stop_session(&record.id, &events).unwrap();
        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("a stubborn process is still ended");

        assert!(!manager.live_count() > 0);
        assert_eq!(
            manager.get_session(&record.id).unwrap().status,
            RuntimeSessionStatus::Stopped
        );
    }

    #[test]
    fn shutdown_leaves_no_child_running() {
        let dir = TempDir::new("pty-shutdown");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, exited) = collector();

        manager
            .start_session(
                &plan_for("/bin/cat", dir.path()),
                request(),
                Arc::clone(&events),
            )
            .unwrap();

        manager.shutdown();
        exited
            .recv_timeout(Duration::from_secs(10))
            .expect("shutdown ends the child");
    }

    /// The milestone's headline claim, against the real CLIs: Claude Code and
    /// Codex CLI painting their own interfaces at the same time, in two panes,
    /// with neither one's output appearing in the other.
    #[test]
    #[ignore = "requires Claude Code and Codex CLI installed"]
    fn the_real_clis_run_concurrently_without_mixing_output() {
        let dir = TempDir::new("pty-real-concurrent");
        let manager = Arc::new(SessionManager::default());
        let (collected, events, _exited) = collector();

        let mut started: Vec<(String, String)> = Vec::new();
        for (index, runtime_id) in [runtime::RUNTIME_CLAUDE_CODE, runtime::RUNTIME_CODEX_CLI]
            .into_iter()
            .enumerate()
        {
            let Ok(plan) = plan_launch(
                "prj_1",
                Some(&dir.path().to_string_lossy()),
                runtime_id,
                &runtime::detect_one,
                &accept_path,
                &[],
                None,
            ) else {
                eprintln!("skipping {runtime_id}: not ready on this machine");
                continue;
            };
            let record = manager
                .start_session(
                    &plan,
                    pane_request("wsc_real", &format!("trm_{index}"), 4),
                    Arc::clone(&events),
                )
                .unwrap_or_else(|error| panic!("{runtime_id} did not start: {error}"));
            started.push((record.id, runtime_id.to_string()));
        }

        if started.len() < 2 {
            eprintln!("skipping: both CLIs must be ready to test concurrency");
            manager.shutdown();
            return;
        }

        // Both are alive at once — the whole point of the milestone.
        assert_eq!(manager.live_count(), 2);

        // Both paint something within a few seconds, each into its own stream.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            let painted: Vec<usize> = started
                .iter()
                .map(|(session_id, _)| {
                    collected
                        .output
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|event| event.owner.session_id == *session_id)
                        .map(|event| event.data.len())
                        .sum()
                })
                .collect();

            if painted.iter().all(|bytes| *bytes > 0) {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "one CLI never painted: {painted:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }

        // Every chunk names exactly one pane, and the sequences are per session.
        let output = collected.output.lock().unwrap();
        for (session_id, _) in &started {
            let mut sequences: Vec<u64> = output
                .iter()
                .filter(|event| event.owner.session_id == *session_id)
                .map(|event| event.sequence)
                .collect();
            assert_eq!(sequences.first(), Some(&0), "a stream did not start at 0");
            let ordered = sequences.clone();
            sequences.sort_unstable();
            assert_eq!(
                ordered, sequences,
                "a session's output arrived out of order"
            );
        }
        drop(output);

        manager.stop_workspace_sessions("wsc_real", &events);
        assert_eq!(manager.live_count(), 0, "a real CLI outlived Stop all");
    }

    /// The tightened allowlist must not cost a signed-in user their session.
    ///
    /// Deliberately a comparison, not an absolute: each CLI's own status command
    /// runs twice, once with the full environment and once with exactly what a
    /// session gets. A CLI that is signed out either way has nothing to preserve
    /// and is skipped; one that is signed in under the full environment must
    /// still be signed in under the restricted one.
    #[test]
    #[ignore = "requires Claude Code or Codex CLI installed"]
    fn the_restricted_environment_keeps_each_cli_signed_in() {
        let parent: Vec<(String, String)> = std::env::vars().collect();
        let restricted = child_environment(&parent, &[]);

        let signed_in = |executable: &str, args: &[&str], env: &[(String, String)]| -> bool {
            let mut command = std::process::Command::new(executable);
            command.args(args).env_clear();
            for (key, value) in env {
                command.env(key, value);
            }
            let Ok(output) = command.output() else {
                return false;
            };
            let reported = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
            .to_lowercase()
            .replace(' ', "");
            !reported.contains("notloggedin")
                && (reported.contains("\"loggedin\":true") || reported.contains("loggedinusing"))
        };

        for (runtime_id, args) in [
            (
                runtime::RUNTIME_CLAUDE_CODE,
                ["auth", "status", "--json"].as_slice(),
            ),
            (runtime::RUNTIME_CODEX_CLI, ["login", "status"].as_slice()),
        ] {
            let Some(executable) =
                runtime::detect_one(runtime_id).and_then(|detection| detection.executable_path)
            else {
                eprintln!("skipping {runtime_id}: not installed");
                continue;
            };

            let before = signed_in(&executable, args, &parent);
            let after = signed_in(&executable, args, &restricted);
            eprintln!("{runtime_id}: signed in before={before} after={after}");

            if !before {
                eprintln!("skipping {runtime_id}: it is not signed in to begin with");
                continue;
            }
            assert!(
                after,
                "{runtime_id} lost its sign-in under the restricted environment"
            );
        }
    }

    /// End to end against whichever CLI is actually installed: resolve the
    /// runtime by id, launch it on a PTY in a real folder, and confirm its
    /// interactive interface renders. Ignored by default because it depends on
    /// the machine — run it with `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore = "requires Claude Code or Codex CLI installed and signed in"]
    fn the_real_clis_start_and_render_inside_a_pty() {
        let _auto = AutoPermission::set(false);
        for runtime_id in [runtime::RUNTIME_CLAUDE_CODE, runtime::RUNTIME_CODEX_CLI] {
            let dir = TempDir::new("pty-real");
            let plan = match plan_launch(
                "prj_1",
                Some(&dir.path().to_string_lossy()),
                runtime_id,
                &runtime::detect_one,
                &accept_path,
                &[],
                None,
            ) {
                Ok(plan) => plan,
                Err(reason) => {
                    eprintln!("skipping {runtime_id}: {reason}");
                    continue;
                }
            };

            assert!(plan.args.is_empty(), "{runtime_id} was given arguments");

            let manager = Arc::new(SessionManager::default());
            let (collected, events, exited) = collector();
            let record = manager
                .start_session(
                    &plan,
                    SessionRequest {
                        columns: 100,
                        rows: 30,
                        ..request()
                    },
                    Arc::clone(&events),
                )
                .unwrap_or_else(|error| panic!("{runtime_id} did not start: {error}"));

            // A real interactive TUI paints something within a few seconds.
            let mut painted = String::new();
            for _ in 0..150 {
                painted = collected
                    .output
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|event| event.data.as_str())
                    .collect();
                if painted.len() > 200 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }

            eprintln!(
                "{runtime_id}: {} bytes painted, escape sequences present: {}",
                painted.len(),
                painted.contains('\u{1b}')
            );
            assert!(
                painted.len() > 200,
                "{runtime_id} printed nothing recognisable"
            );
            assert!(
                painted.contains('\u{1b}'),
                "{runtime_id} did not render a terminal interface"
            );

            manager.stop_session(&record.id, &events).unwrap();
            exited
                .recv_timeout(Duration::from_secs(15))
                .unwrap_or_else(|_| panic!("{runtime_id} did not stop"));
            assert!(!manager.live_count() > 0);

            // The launch folder is untouched: no session metadata is written
            // into the project, and the CLI was not asked to change anything.
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                0,
                "{runtime_id} left files in the working directory"
            );
        }
    }

    #[test]
    fn a_session_record_never_carries_a_credential_or_any_output() {
        let record = RuntimeSessionRecord {
            id: "ses_1".to_string(),
            project_id: "prj_1".to_string(),
            task_id: None,
            agent_role: AgentRole::Builder,
            runtime_id: "claude-code".to_string(),
            runtime_name: "Claude Code".to_string(),
            runtime_version: Some("2.1.220".to_string()),
            executable_path: "/usr/local/bin/claude".to_string(),
            working_directory: Some("/projects/alpha".to_string()),
            status: RuntimeSessionStatus::Running,
            started_at: Some(1),
            completed_at: None,
            exit_code: None,
            termination_reason: None,
            terminal_columns: 80,
            terminal_rows: 24,
            parent_session_id: None,
            agent_run_id: Some("run_1".to_string()),
            workspace_configuration_id: Some("wsc_1".to_string()),
            terminal_configuration_id: Some("trm_1".to_string()),
            transport: SessionTransport::Pty,
        };

        let json = serde_json::to_value(&record).unwrap();
        let object = json.as_object().unwrap();
        for forbidden in ["output", "transcript", "input", "token", "apiKey", "env"] {
            assert!(
                !object.contains_key(forbidden),
                "a session record carries `{forbidden}`"
            );
        }

        let agent = RuntimeSessionRecord {
            working_directory: None,
            workspace_configuration_id: None,
            ..record
        };
        let json = serde_json::to_value(&agent).unwrap();
        assert!(json["workingDirectory"].is_null());
        assert!(json["workspaceConfigurationId"].is_null());
    }

    /// A record written before panes owned sessions must still load, and must
    /// not have ownership invented for it.
    #[test]
    fn a_legacy_session_record_loads_without_invented_ownership() {
        let legacy = serde_json::json!({
            "id": "ses_old", "projectId": "prj_1", "taskId": null, "agentRole": "builder",
            "runtimeId": "claude-code", "runtimeName": "Claude Code", "runtimeVersion": null,
            "executablePath": "/usr/local/bin/claude", "workingDirectory": "/projects/alpha",
            "status": "stopped", "startedAt": 1, "completedAt": 2, "exitCode": 0,
            "terminationReason": null, "terminalColumns": 80, "terminalRows": 24,
            "parentSessionId": null, "agentRunId": null
        });

        let parsed: RuntimeSessionRecord = serde_json::from_value(legacy).unwrap();
        assert_eq!(parsed.workspace_configuration_id, None);
        assert_eq!(parsed.terminal_configuration_id, None);
    }

    /// Every event says which pane it belongs to, at the top level, so the
    /// renderer can drop anything that is not its own.
    #[test]
    fn every_event_carries_its_owning_pane() {
        let owner = SessionOwner {
            session_id: "ses_1".to_string(),
            project_id: "prj_1".to_string(),
            workspace_configuration_id: Some("wsc_1".to_string()),
            terminal_configuration_id: Some("trm_3".to_string()),
        };

        for json in [
            serde_json::to_value(RuntimeOutputEvent {
                owner: owner.clone(),
                sequence: 0,
                data: "x".to_string(),
            })
            .unwrap(),
            serde_json::to_value(RuntimeStatusEvent {
                owner: owner.clone(),
                status: RuntimeSessionStatus::Running,
                timestamp: 1,
                summary: String::new(),
            })
            .unwrap(),
            serde_json::to_value(RuntimeExitEvent {
                owner: owner.clone(),
                exit_code: None,
                termination_reason: String::new(),
                timestamp: 1,
            })
            .unwrap(),
        ] {
            assert_eq!(json["sessionId"], "ses_1");
            assert_eq!(json["projectId"], "prj_1");
            assert_eq!(json["workspaceConfigurationId"], "wsc_1");
            assert_eq!(json["terminalConfigurationId"], "trm_3");
        }
    }

    /// A guard, not a behaviour test: if a global one-session gate or a
    /// general-purpose launcher is reintroduced, this fails.
    #[test]
    fn the_source_keeps_no_global_session_gate_and_no_shell() {
        let source = include_str!("session.rs");
        // Only the shipping code: this module names the forbidden strings in
        // order to forbid them.
        let shipping = source
            .split_once("#[cfg(test)]")
            .map(|(code, _)| code)
            .unwrap_or(source);
        let code = shipping
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");

        for forbidden in [
            "has_live_session",
            "active_session",
            "/bin/sh",
            "/bin/bash",
            "cmd.exe",
            "powershell",
            "--dangerously-skip-permissions",
            "--yolo",
        ] {
            assert!(
                !code.contains(forbidden),
                "`{forbidden}` is back in the session manager"
            );
        }

        // The launcher takes a resolved plan, never a caller-supplied program.
        assert!(code.contains("plan.executable"));
        assert!(code.contains("args: &[&str]"));
    }

    #[test]
    fn five_sessions_stop_in_one_batch_operation() {
        let dir = TempDir::new("pty-five-stop");
        let manager = Arc::new(SessionManager::default());
        let (_collected, events, _exited) = collector();
        let plan = plan_for("/bin/cat", dir.path());
        let mut ids = Vec::new();
        let mut start_error = None;

        for index in 0..5 {
            match manager.start_session(
                &plan,
                pane_request("wsc_1", &format!("trm_{index}"), 5),
                Arc::clone(&events),
            ) {
                Ok(record) => ids.push(record.id),
                Err(error) => {
                    start_error = Some(error);
                    break;
                }
            }
        }

        let started_at = std::time::Instant::now();
        let stopped = manager.stop_sessions(&ids, &events);
        let elapsed = started_at.elapsed();
        assert!(
            start_error.is_none(),
            "failed to start a test session: {start_error:?}"
        );
        assert_eq!(ids.len(), 5, "test did not create five sessions");
        assert_eq!(stopped, ids, "one batch must stop every started session");
        assert_eq!(manager.live_count(), 0);
        eprintln!("five-session batch stop: {} ms", elapsed.as_millis());
    }
}
