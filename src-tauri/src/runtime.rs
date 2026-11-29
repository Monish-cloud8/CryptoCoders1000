//! Detection of locally installed coding-agent CLIs.
//!
//! What an agent *is* lives in `agents.rs`. This module is only the part that
//! runs something to find out whether it is there, and its security shape
//! matters more than what it reports:
//!
//! * The renderer cannot influence what runs. Every executable name and every
//!   detection argument comes from a compile-time manifest, and the detection
//!   command takes no parameters at all. The one thing a user may change — an
//!   agent's executable and arguments — is validated in `agents.rs` before it
//!   is stored, and is read back from the workspace rather than from a call.
//! * Only the CLI's own `--version` and, where the vendor documents one, its
//!   own authentication-status command are ever run. No prompt is sent, no
//!   session is started, and no project command is executed. An agent with no
//!   documented status command is never asked a guessed one.
//! * FlagForge AI never opens a credential file. Authentication is whatever the
//!   official CLI reports about itself.
//! * Raw output never leaves this module. Only allowlisted fields are read and
//!   mapped onto fixed labels, so an account email or organisation printed by a
//!   CLI cannot reach the payload, the workspace file or a log line.
//! * Every child runs with stdin closed and a hard timeout, so a CLI that waits
//!   for input or hangs cannot block FlagForge AI.

use crate::agents::{
    self, AgentCapabilities, AgentKind, AuthenticationMethod, InvocationConfidence, OutputFormat,
};
use crate::credentials::redact;
use crate::store::now_millis;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const RUNTIME_CLAUDE_CODE: &str = agents::AGENT_CLAUDE_CODE;
pub const RUNTIME_CODEX_CLI: &str = agents::AGENT_CODEX_CLI;

/// How long one detection command may run before it is killed.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(4);
/// How often the child is polled while waiting.
const POLL_INTERVAL: Duration = Duration::from_millis(25);
/// How much of a command's output is kept for parsing.
const MAX_OUTPUT_CHARS: usize = 8_000;
/// Longest version string surfaced. Anything longer is not a version.
const MAX_VERSION_CHARS: usize = 80;
/// How an agent's process is obtained. The same three kinds `agents.rs`
/// declares, re-exported so the renderer contract has one name for them.
pub type RuntimeKind = AgentKind;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeInstallationStatus {
    Installed,
    NotInstalled,
    /// The executable is on disk but would not run.
    Invalid,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeAuthenticationStatus {
    Authenticated,
    NotAuthenticated,
    /// The runtime has no way to report authentication without a session.
    Unsupported,
    Unknown,
    CheckFailed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuntimeReadiness {
    Ready,
    InstallationRequired,
    AuthenticationRequired,
    /// Installed and runnable, but FlagForge AI could not confirm that it is
    /// signed in — usually because the CLI documents no status command, and
    /// sometimes because its executable name itself is unconfirmed. It may be
    /// launched: the CLI will ask for whatever it still needs, in its own words.
    Unverified,
    /// Reserved for a minimum-version gate. Nothing produces it yet, because
    /// FlagForge AI does not require a minimum version of any CLI.
    UnsupportedVersion,
    CheckFailed,
}

/// What FlagForge AI will actually do with a runtime. Declared per agent in
/// `agents.rs`, never widened here.
pub type RuntimeCapability = AgentCapabilities;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeDetection {
    pub runtime_id: String,
    pub display_name: String,
    /// A key the renderer maps to a glyph. Never a URL or a path.
    pub icon_key: String,
    pub kind: RuntimeKind,
    pub installation_status: RuntimeInstallationStatus,
    pub authentication_status: RuntimeAuthenticationStatus,
    pub readiness: RuntimeReadiness,
    pub executable_path: Option<String>,
    pub version: Option<String>,
    /// A fixed label, never text passed through from the CLI.
    pub authentication_method_summary: Option<String>,
    pub authentication_method: AuthenticationMethod,
    pub capabilities: RuntimeCapability,
    pub output_formats: Vec<OutputFormat>,
    /// Whether FlagForge AI could confirm how this agent is invoked.
    pub confidence: InvocationConfidence,
    /// True when this entry came from the machine scan rather than from the
    /// agent manifest: an executable found on this machine that FlagForge AI
    /// claims nothing about beyond that it exists and runs.
    #[serde(default)]
    pub discovered: bool,
    /// The exact arguments a launch would pass, so the screen shows the real
    /// command rather than a description of one.
    pub launch_arguments: Vec<String>,
    /// True when the user has stored an executable or arguments for this agent.
    pub configured: bool,
    /// Names of variables forwarded from the user's shell. Names only.
    pub forwarded_environment_names: Vec<String>,
    pub warnings: Vec<String>,
    /// Why an agent is unverified, in the user's words. Shown verbatim.
    pub note: Option<String>,
    /// Milliseconds since the Unix epoch, as a string so the JSON contract does
    /// not depend on a number type.
    pub checked_at: String,
    /// The official command the user runs themselves to sign in. FlagForge AI
    /// shows it; it never runs it. Empty when none is documented.
    pub login_command: String,
    pub documentation_url: String,
}

#[cfg(test)]
impl RuntimeDetection {
    /// An installed, signed-in detection for one agent, for tests in the other
    /// modules that reason about readiness. Everything not about readiness is
    /// taken from the agent's own manifest, so a fixture cannot drift into
    /// claiming a capability the real manifest does not.
    pub fn fixture(runtime_id: &str, readiness: RuntimeReadiness) -> Self {
        let manifest = agents::manifest(runtime_id).expect("a known agent");
        Self {
            runtime_id: runtime_id.to_string(),
            display_name: manifest.display_name.to_string(),
            icon_key: manifest.icon_key.to_string(),
            kind: manifest.kind,
            installation_status: match readiness {
                RuntimeReadiness::InstallationRequired => RuntimeInstallationStatus::NotInstalled,
                _ => RuntimeInstallationStatus::Installed,
            },
            authentication_status: match readiness {
                RuntimeReadiness::AuthenticationRequired => {
                    RuntimeAuthenticationStatus::NotAuthenticated
                }
                _ => RuntimeAuthenticationStatus::Authenticated,
            },
            readiness,
            executable_path: Some(format!("/usr/local/bin/{runtime_id}")),
            version: Some("1.0.0".to_string()),
            authentication_method_summary: Some("account".to_string()),
            authentication_method: manifest.authentication_method,
            capabilities: manifest.capabilities,
            output_formats: manifest.output_formats.to_vec(),
            confidence: manifest.confidence,
            discovered: false,
            launch_arguments: manifest
                .launch_args
                .iter()
                .map(|arg| (*arg).to_string())
                .collect(),
            configured: false,
            forwarded_environment_names: Vec::new(),
            warnings: Vec::new(),
            note: manifest.note.map(str::to_string),
            checked_at: "1".to_string(),
            login_command: manifest.login_command.unwrap_or_default().to_string(),
            documentation_url: manifest.documentation_url.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a fixed command with stdin closed and a hard timeout. A child that
/// blocks — waiting for input, or filling its output pipe — is killed rather
/// than allowed to hold the app.
fn run_command(program: &Path, args: &[&str]) -> Result<CommandOutput, String> {
    let launch_args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let invocation = crate::process::invocation(program, &launch_args);
    let mut command = crate::process::command(&invocation.program);
    command.args(&invocation.args);
    if let Some(path) = agents::runtime_path() {
        command.env("PATH", path);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not be started: {error}"))?;

    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let finished = loop {
        match child.try_wait() {
            Ok(Some(_)) => break true,
            Ok(None) => {
                if Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("could not be waited for: {error}"));
            }
        }
    };

    if !finished {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!(
            "did not finish within {} seconds",
            COMMAND_TIMEOUT.as_secs()
        ));
    }

    let output = child
        .wait_with_output()
        .map_err(|error| format!("output could not be read: {error}"))?;

    Ok(CommandOutput {
        success: output.status.success(),
        stdout: cap(&String::from_utf8_lossy(&output.stdout)),
        stderr: cap(&String::from_utf8_lossy(&output.stderr)),
    })
}

fn cap(text: &str) -> String {
    match text.char_indices().nth(MAX_OUTPUT_CHARS) {
        Some((index, _)) => text[..index].to_string(),
        None => text.to_string(),
    }
}

/// The result of a project command a ProofCheck scan runs — a build, a test
/// suite, or a security scanner. Unlike [`CommandOutput`] it reports the exit
/// code and whether the program could even start, because to a scan a failed
/// build and a missing binary are different facts.
#[derive(Debug, Clone)]
pub struct ProjectCommandOutput {
    pub ran: bool,
    pub code: Option<i32>,
    /// Unix terminating signal when the process exited because of one. `None`
    /// on platforms that do not expose it or for ordinary numeric exits.
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    pub missing_executable: bool,
    pub duration_ms: u64,
    pub stdout: String,
    pub stderr: String,
}

/// Bounded project command execution, with cancellation and process-tree cleanup.
pub fn run_project_command_cancellable(
    working_dir: &Path,
    program: &str,
    args: &[String],
    timeout_ms: u64,
    output_cap: usize,
    cancelled: &dyn Fn() -> bool,
) -> ProjectCommandOutput {
    use std::io::Read;
    let started = Instant::now();
    let executable = agents::find_on_path(program).unwrap_or_else(|| PathBuf::from(program));
    let invocation = crate::process::invocation(&executable, args);
    let mut command = crate::process::command(&invocation.program);
    command
        .args(&invocation.args)
        .current_dir(working_dir)
        .env("CI", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    if cancelled() {
        return ProjectCommandOutput {
            ran: false,
            code: None,
            signal: None,
            timed_out: false,
            cancelled: true,
            missing_executable: false,
            duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
            stdout: String::new(),
            stderr: "Cancelled before execution.".into(),
        };
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return ProjectCommandOutput {
                ran: false,
                code: None,
                signal: None,
                timed_out: false,
                cancelled: false,
                missing_executable: error.kind() == std::io::ErrorKind::NotFound,
                duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                stdout: String::new(),
                stderr: format!("The command could not start: {error}"),
            }
        }
    };
    // Drain both pipes concurrently, retaining at most output_cap bytes each.
    // A noisy command must not allocate unbounded RAM or block on a full pipe.
    fn drain(
        mut pipe: impl Read + Send + 'static,
        cap: usize,
    ) -> std::sync::mpsc::Receiver<String> {
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        kept.extend_from_slice(&chunk[..n.min(cap.saturating_sub(kept.len()))])
                    }
                }
            }
            let _ = sender.send(String::from_utf8_lossy(&kept).into_owned());
        });
        receiver
    }
    let stdout = drain(child.stdout.take().expect("piped stdout"), output_cap);
    let stderr = drain(child.stderr.take().expect("piped stderr"), output_cap);
    let deadline = Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let mut timed_out = false;
    let mut was_cancelled = false;
    let mut wait_failed = false;
    let exit_status = loop {
        if cancelled() {
            was_cancelled = true;
            break None;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            break None;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Err(_) => {
                wait_failed = true;
                break None;
            }
            Ok(None) => std::thread::sleep(POLL_INTERVAL),
        }
    };
    let code = exit_status.as_ref().and_then(|status| status.code());
    #[cfg(unix)]
    let signal = {
        use std::os::unix::process::ExitStatusExt;
        exit_status.as_ref().and_then(|status| status.signal())
    };
    #[cfg(not(unix))]
    let signal = None;
    // Kill only this command's process tree when cancellation or timeout made
    // the result untrusted. A normally exited process group must be left
    // alone so a reused pid cannot ever target an unrelated process.
    #[cfg(unix)]
    if exit_status.is_none() {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    #[cfg(windows)]
    if exit_status.is_none() {
        let _ = crate::process::command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    if exit_status.is_none() {
        let _ = child.kill();
    }
    let _ = child.wait();
    // A descendant that detached itself cannot hold this scan open forever.
    let stdout = stdout
        .recv_timeout(Duration::from_millis(500))
        .unwrap_or_default();
    let mut stderr = stderr
        .recv_timeout(Duration::from_millis(500))
        .unwrap_or_default();
    if was_cancelled {
        stderr.push_str("\nCommand cancelled; result is untested.");
    } else if timed_out {
        stderr.push_str("\nCommand timed out; result is untested.");
    } else if wait_failed {
        stderr.push_str("\nProofCheck could not observe command completion; result is untested.");
    } else if let Some(signal) = signal {
        stderr.push_str(&format!("\nCommand terminated by signal {signal}."));
    }
    ProjectCommandOutput {
        ran: true,
        code,
        signal,
        timed_out,
        cancelled: was_cancelled,
        missing_executable: false,
        duration_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        stdout,
        stderr,
    }
}

/// `git status --porcelain` in `dir`, or `None` when it is not a git repository
/// or git is not installed. A read-only inspection ProofCheck uses to prove a
/// scan changed nothing. Runs the `git` program directly with an argument list,
/// never through a shell.
pub fn git_status_porcelain(dir: &Path) -> Option<String> {
    let output = crate::process::command("git")
        .args(["status", "--porcelain"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// True for a token like `2.1.220`, `v0.144.1` or `1.2.3-beta.4`.
fn looks_like_version(token: &str) -> bool {
    let core = token.trim_start_matches('v');
    core.contains('.')
        && core.starts_with(|c: char| c.is_ascii_digit())
        && core.chars().all(|c| {
            c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | '_') || c.is_ascii_alphabetic()
        })
}

/// The version out of the CLI's banner, so `2.1.220 (Claude Code)` and
/// `codex-cli 0.144.1` both read as a version beside the runtime's own name.
/// A banner with no recognisable version is kept whole rather than guessed at.
fn parse_version(stdout: &str) -> Option<String> {
    let line = stdout.lines().find(|line| !line.trim().is_empty())?.trim();
    if line.chars().count() > MAX_VERSION_CHARS {
        return None;
    }

    let version = line
        .split_whitespace()
        .map(|token| {
            token.trim_matches(|c: char| {
                !(c.is_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
            })
        })
        .find(|token| looks_like_version(token))
        .map(|token| token.trim_start_matches('v').to_string())
        .unwrap_or_else(|| line.to_string());

    Some(redact(&version))
}

/// Readiness is never better than the evidence. Anything FlagForge AI could not
/// confirm reports `Unverified` or `CheckFailed` rather than assuming the
/// runtime is usable.
fn derive_readiness(
    installation: RuntimeInstallationStatus,
    authentication: RuntimeAuthenticationStatus,
    confidence: InvocationConfidence,
    method: AuthenticationMethod,
) -> RuntimeReadiness {
    // A runnable executable FlagForge AI could not identify is never reported as
    // ready, however cheerfully it answered.
    let confirmed = |ready: RuntimeReadiness| match confidence {
        InvocationConfidence::Documented => ready,
        InvocationConfidence::Unverified => RuntimeReadiness::Unverified,
    };

    match (installation, authentication) {
        (RuntimeInstallationStatus::NotInstalled, _) => RuntimeReadiness::InstallationRequired,
        (RuntimeInstallationStatus::Invalid, _) | (RuntimeInstallationStatus::Unknown, _) => {
            RuntimeReadiness::CheckFailed
        }
        (RuntimeInstallationStatus::Installed, RuntimeAuthenticationStatus::Authenticated) => {
            confirmed(RuntimeReadiness::Ready)
        }
        (RuntimeInstallationStatus::Installed, RuntimeAuthenticationStatus::NotAuthenticated) => {
            RuntimeReadiness::AuthenticationRequired
        }
        (RuntimeInstallationStatus::Installed, RuntimeAuthenticationStatus::Unsupported) => {
            match method {
                // A shell signs into nothing and a custom agent's variables
                // are whatever the user's own shell holds. There is no sign-in
                // state to be unsure about, so "unverified" would be a warning
                // about a question nobody asked.
                AuthenticationMethod::NotApplicable | AuthenticationMethod::Environment => {
                    confirmed(RuntimeReadiness::Ready)
                }
                // Installed and runnable, but the CLI documents no status
                // command. Launchable — it will say what it needs itself.
                AuthenticationMethod::CliManaged | AuthenticationMethod::Unknown => {
                    RuntimeReadiness::Unverified
                }
            }
        }
        // A failed probe is different from an agent that has no probe at all:
        // the vendor gave us a check, but it did not complete. Keep the
        // runtime unlaunchable until the next refresh rather than opening a
        // CLI that may immediately paint its own login error into the pane.
        (RuntimeInstallationStatus::Installed, RuntimeAuthenticationStatus::CheckFailed) => {
            RuntimeReadiness::CheckFailed
        }
        // A successful probe with an unfamiliar payload is still an installed,
        // runnable CLI. It remains launchable, but FlagForge AI makes no claim
        // about its sign-in state.
        (RuntimeInstallationStatus::Installed, RuntimeAuthenticationStatus::Unknown) => {
            RuntimeReadiness::Unverified
        }
    }
}

type Runner<'a> = &'a dyn Fn(&Path, &[&str]) -> Result<CommandOutput, String>;

/// Detects one agent through its adapter. Nothing here branches on an agent id.
fn detect_with(
    agent_id: &str,
    executable: Option<PathBuf>,
    run: Runner<'_>,
) -> Option<RuntimeDetection> {
    let adapter = agents::adapter(agent_id)?;
    let manifest = adapter.manifest();
    let user = agents::override_for(agent_id);
    let user = user.as_ref();

    let base = RuntimeDetection {
        runtime_id: manifest.id.to_string(),
        display_name: adapter.display_name(user),
        icon_key: adapter.icon_key(user),
        kind: manifest.kind,
        installation_status: RuntimeInstallationStatus::NotInstalled,
        authentication_status: RuntimeAuthenticationStatus::Unknown,
        readiness: RuntimeReadiness::InstallationRequired,
        executable_path: None,
        version: None,
        authentication_method_summary: None,
        authentication_method: manifest.authentication_method,
        capabilities: manifest.capabilities,
        output_formats: manifest.output_formats.to_vec(),
        confidence: manifest.confidence,
        discovered: false,
        launch_arguments: adapter.launch_arguments(user),
        configured: user.is_some_and(|entry| {
            entry.executable_path.is_some()
                || !entry.args.is_empty()
                || !entry.environment_names.is_empty()
        }),
        forwarded_environment_names: user
            .map(|entry| entry.environment_names.clone())
            .unwrap_or_default(),
        warnings: Vec::new(),
        note: manifest.note.map(str::to_string),
        checked_at: now_millis().to_string(),
        login_command: manifest.login_command.unwrap_or_default().to_string(),
        documentation_url: manifest.documentation_url.to_string(),
    };

    let Some(executable) = executable else {
        return Some(RuntimeDetection {
            warnings: vec![missing_executable_warning(manifest)],
            ..base
        });
    };

    // Resolved for display and for the child process; a failure here is not
    // fatal, the located path still works.
    let resolved = std::fs::canonicalize(&executable).unwrap_or_else(|_| executable.clone());
    let mut warnings: Vec<String> = Vec::new();

    // A shell prints no version banner and is not asked for one: `zsh --version`
    // is harmless but says nothing FlagForge AI shows, and the point of this agent
    // is that it is not interrogated like a coding CLI.
    let (installation_status, version) = if manifest.version_args.is_empty() {
        (RuntimeInstallationStatus::Installed, None)
    } else {
        match run(&resolved, manifest.version_args) {
            Err(reason) => {
                warnings.push(redact(&format!(
                    "`{} {}` {reason}",
                    display_executable(&resolved),
                    manifest.version_args.join(" ")
                )));
                (RuntimeInstallationStatus::Invalid, None)
            }
            Ok(output) if !output.success => {
                warnings.push(format!(
                    "`{}` is installed but did not report a version.",
                    display_executable(&resolved)
                ));
                (RuntimeInstallationStatus::Invalid, None)
            }
            Ok(output) => {
                let version =
                    parse_version(&output.stdout).or_else(|| parse_version(&output.stderr));
                if version.is_none() {
                    warnings.push(format!(
                        "`{}` ran but its version could not be read.",
                        display_executable(&resolved)
                    ));
                }
                (RuntimeInstallationStatus::Installed, version)
            }
        }
    };

    let (authentication_status, method) =
        if installation_status != RuntimeInstallationStatus::Installed {
            (RuntimeAuthenticationStatus::Unknown, None)
        } else if let Some(probe) = manifest.auth_probe {
            match run(&resolved, probe.args) {
                Ok(output) => {
                    let reading = adapter.read_authentication(&output);
                    warnings.extend(reading.warnings);
                    let status = match (reading.signed_in, reading.check_failed) {
                        (Some(true), _) => RuntimeAuthenticationStatus::Authenticated,
                        (Some(false), _) => RuntimeAuthenticationStatus::NotAuthenticated,
                        (None, true) => RuntimeAuthenticationStatus::CheckFailed,
                        (None, false) => RuntimeAuthenticationStatus::Unknown,
                    };
                    (status, reading.method_summary)
                }
                Err(reason) => {
                    warnings.push(redact(&format!(
                        "`{} {}` {reason}",
                        display_executable(&resolved),
                        probe.args.join(" ")
                    )));
                    (RuntimeAuthenticationStatus::CheckFailed, None)
                }
            }
        } else {
            // No documented status command. Nothing is run and nothing is
            // claimed — this is the honest half of "Unverified".
            (RuntimeAuthenticationStatus::Unsupported, None)
        };

    Some(RuntimeDetection {
        installation_status,
        authentication_status,
        readiness: derive_readiness(
            installation_status,
            authentication_status,
            manifest.confidence,
            manifest.authentication_method,
        ),
        // Deliberately not redacted. This path is FlagForge AI's own resolution
        // of a known executable name in a known directory, so it holds nothing
        // a CLI printed — and the redactor treats any long path segment as an
        // opaque key, which would replace the whole path the user asked to see.
        executable_path: Some(resolved.to_string_lossy().into_owned()),
        version,
        authentication_method_summary: method,
        warnings,
        ..base
    })
}

/// The file name, for a message about a command that did not work. The full
/// path is already on the card; repeating it inside a sentence is unreadable.
fn display_executable(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn missing_executable_warning(manifest: &agents::AgentManifest) -> String {
    match (manifest.kind, manifest.executables.first()) {
        (AgentKind::Custom, _) => "No executable is configured for this agent yet.".to_string(),
        (AgentKind::Shell, _) => "No login shell could be found. Set one below.".to_string(),
        (_, None) => {
            "FlagForge AI has no confirmed executable name for this agent. Set one below and it \
             will launch exactly what you name."
                .to_string()
        }
        (_, Some(name)) => {
            format!("`{name}` was not found on your PATH or in the usual install locations.")
        }
    }
}

fn resolve_for(agent_id: &str) -> Option<PathBuf> {
    let adapter = agents::adapter(agent_id)?;
    let user = agents::override_for(agent_id);
    adapter.resolve_executable(user.as_ref())
}

/* --- discovered CLIs ---------------------------------------------------
 *
 * The machine scan: every executable on this machine that no manifest claims
 * is still reported, because an agent FlagForge AI does not know is not the
 * same thing as an agent that is not there. A discovered CLI is a fact about
 * the machine — its path — and nothing more: no version probe is run, no
 * sign-in state is claimed, and its confidence is Unverified by construction.
 * It may be launched, exactly as the user would launch it themselves. */

/// The id prefix that marks a detection as a discovered executable rather than
/// a manifest agent. No manifest id starts with it.
pub const DISCOVERED_RUNTIME_PREFIX: &str = "cli-";

/// The runtime id one discovered executable is reported under. The name is
/// slugged to the characters an id may carry, so a file name with anything
/// unusual in it still maps onto one stable id.
pub fn discovered_runtime_id(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("{DISCOVERED_RUNTIME_PREFIX}{slug}")
}

pub fn is_discovered_runtime_id(runtime_id: &str) -> bool {
    runtime_id.starts_with(DISCOVERED_RUNTIME_PREFIX)
}

/// The detection one discovered executable is reported as.
///
/// Deliberately never runs the executable: `--version` is only ever run on a
/// name a manifest vouches for, and a file FlagForge AI does not know is not
/// asked questions either.
fn discovered_detection(name: &str, path: &Path) -> RuntimeDetection {
    let known = agents::KNOWN_DISCOVERED_CLIS
        .iter()
        .find(|(executable, _, _)| *executable == name);
    let (display_name, documentation_url) = match known {
        Some((_, display, url)) => ((*display).to_string(), (*url).to_string()),
        None => (name.to_string(), String::new()),
    };
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let installation = RuntimeInstallationStatus::Installed;
    let authentication = RuntimeAuthenticationStatus::Unsupported;

    RuntimeDetection {
        runtime_id: discovered_runtime_id(name),
        display_name,
        icon_key: "custom".to_string(),
        kind: AgentKind::Cli,
        installation_status: installation,
        authentication_status: authentication,
        readiness: derive_readiness(
            installation,
            authentication,
            InvocationConfidence::Unverified,
            AuthenticationMethod::Unknown,
        ),
        executable_path: Some(resolved.to_string_lossy().into_owned()),
        version: None,
        authentication_method_summary: None,
        authentication_method: AuthenticationMethod::Unknown,
        capabilities: AgentCapabilities::terminal_only(),
        output_formats: vec![OutputFormat::Terminal],
        confidence: InvocationConfidence::Unverified,
        discovered: true,
        launch_arguments: Vec::new(),
        configured: false,
        forwarded_environment_names: Vec::new(),
        warnings: Vec::new(),
        note: Some(format!(
            "FlagForge AI found `{name}` on this machine and claims nothing about it. \
             It launches as its own interactive interface, in the selected project \
             directory."
        )),
        checked_at: now_millis().to_string(),
        login_command: String::new(),
        documentation_url,
    }
}

/// Every discovered executable on this machine, as detections, named and
/// sorted so the list is stable between scans.
fn detect_discovered() -> Vec<RuntimeDetection> {
    let mut detections: Vec<RuntimeDetection> = agents::discover_executables()
        .into_iter()
        .map(|(name, path)| discovered_detection(&name, &path))
        .collect();
    detections.sort_by(|left, right| {
        left.display_name
            .to_ascii_lowercase()
            .cmp(&right.display_name.to_ascii_lowercase())
    });
    detections
}

/// Resolves one discovered id straight from the machine scan, for a launch
/// that arrives before any full detection has run in this process.
fn detect_discovered_one(runtime_id: &str) -> Option<RuntimeDetection> {
    if !is_discovered_runtime_id(runtime_id) {
        return None;
    }
    agents::discover_executables()
        .into_iter()
        .find(|(name, _)| discovered_runtime_id(name) == runtime_id)
        .map(|(name, path)| discovered_detection(&name, &path))
}

/// Process-lifetime detection results. Configuration changes, an explicit
/// Settings refresh, and the launch preflight all clear this before asking a
/// CLI again.
#[derive(Default)]
struct RuntimeDetectionCache {
    all: Option<Vec<RuntimeDetection>>,
    one: BTreeMap<String, Option<RuntimeDetection>>,
}

impl RuntimeDetectionCache {
    fn invalidate(&mut self) {
        self.all = None;
        self.one.clear();
    }

    fn all_or_detect(
        &mut self,
        detect: impl FnOnce() -> Vec<RuntimeDetection>,
    ) -> Vec<RuntimeDetection> {
        if let Some(detected) = &self.all {
            return detected.clone();
        }

        let detected = detect();
        for entry in &detected {
            self.one
                .insert(entry.runtime_id.clone(), Some(entry.clone()));
        }
        self.all = Some(detected.clone());
        detected
    }

    fn one_or_detect(
        &mut self,
        runtime_id: &str,
        detect: impl FnOnce() -> Option<RuntimeDetection>,
    ) -> Option<RuntimeDetection> {
        if let Some(detected) = &self.all {
            return detected
                .iter()
                .find(|entry| entry.runtime_id == runtime_id)
                .cloned();
        }
        if let Some(detected) = self.one.get(runtime_id) {
            return detected.clone();
        }

        let detected = detect();
        self.one.insert(runtime_id.to_string(), detected.clone());
        detected
    }
}

fn detection_cache() -> &'static Mutex<RuntimeDetectionCache> {
    static CACHE: OnceLock<Mutex<RuntimeDetectionCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(RuntimeDetectionCache::default()))
}

/// Forces the next detection to ask the CLI again.
pub fn invalidate_cache() {
    detection_cache()
        .lock()
        .expect("runtime detection cache lock")
        .invalidate();
}

fn detect_all_uncached() -> Vec<RuntimeDetection> {
    let ids: Vec<&'static str> = agents::manifests().iter().map(|entry| entry.id).collect();
    let mut detections: Vec<RuntimeDetection> = std::thread::scope(|scope| {
        let handles: Vec<_> = ids
            .iter()
            .map(|id| scope.spawn(move || detect_with(id, resolve_for(id), &run_command)))
            .collect();
        handles
            .into_iter()
            .filter_map(|handle| handle.join().ok().flatten())
            .collect()
    });
    // The manifest agents first, then everything else this machine has: the
    // scan never hides a CLI FlagForge AI does not know.
    detections.extend(detect_discovered());
    detections
}

/// Detects every supported runtime. Runs only each manifest's fixed commands.
///
/// Fanned out across threads: nineteen agents each allowed four seconds would
/// be over a minute in sequence. The result stays in process memory until
/// configuration changes, Settings explicitly refreshes it, or a launch
/// preflight forces a fresh check.
pub fn detect_all() -> Vec<RuntimeDetection> {
    detection_cache()
        .lock()
        .expect("runtime detection cache lock")
        .all_or_detect(detect_all_uncached)
}

/// Detection for one runtime, reusing the process-lifetime cache until explicit
/// invalidation.
pub fn detect_one(runtime_id: &str) -> Option<RuntimeDetection> {
    detection_cache()
        .lock()
        .expect("runtime detection cache lock")
        .one_or_detect(runtime_id, || {
            detect_with(runtime_id, resolve_for(runtime_id), &run_command)
                .or_else(|| detect_discovered_one(runtime_id))
        })
}

/// The runtime ids ProofCheck's scan agents may run under, in order of
/// preference: Claude Code first, then any other agent CLI on this machine —
/// but only ones that document a non-interactive **read-only** stance. Gemini
/// CLI and OpenCode are deliberately absent: their headless modes carry no
/// documented read-only stance (Gemini's plan mode is documented to escalate
/// to full-auto when non-interactive), so FlagForge AI will not hand them an
/// unattended scan of the user's own directory. Adding a CLI here later means
/// adding its read-only launch to `models::automation_launch_flags` first.
pub const AUTOMATION_RUNTIME_ORDER: &[&str] = &[RUNTIME_CLAUDE_CODE, RUNTIME_CODEX_CLI];

/// The runtime ProofCheck's scan agents will run under, picked from a set of
/// detections. One of the four id constants; never a runtime id invented at
/// runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRuntimePick {
    pub runtime_id: &'static str,
    pub display_name: String,
    /// True when the pick is not the preferred default.
    pub fell_back: bool,
    /// True when FlagForge AI could confirm the CLI is signed in; false when the
    /// sign-in state is unproven (still launchable).
    pub signed_in_confirmed: bool,
}

fn can_run_unattended(detection: &RuntimeDetection) -> bool {
    detection.capabilities.headless
        && matches!(
            detection.installation_status,
            RuntimeInstallationStatus::Installed
        )
        && !matches!(
            detection.readiness,
            RuntimeReadiness::InstallationRequired
                | RuntimeReadiness::AuthenticationRequired
                | RuntimeReadiness::CheckFailed
                | RuntimeReadiness::UnsupportedVersion
        )
}

fn is_signed_in(detection: &RuntimeDetection) -> bool {
    matches!(
        detection.authentication_status,
        RuntimeAuthenticationStatus::Authenticated
    )
}

/// Picks the runtime ProofCheck's scan agents will run under. Pure: it never
/// shells out, so the picker is unit-testable against fixture detections.
///
/// The rules, exactly:
/// 1. The preferred default (Claude Code) wins when it can run unattended:
///    installed, and its sign-in not known to be missing. A CLI whose sign-in
///    state FlagForge AI cannot read (`Unverified`) still wins — refusing it
///    would make every agent without a status command undrivable over a
///    question its own first prompt answers.
/// 2. Otherwise the first other runtime in [`AUTOMATION_RUNTIME_ORDER`] that
///    can run unattended wins, with a runtime confirmed signed in beating one
///    whose sign-in is unproven.
/// 3. No candidate qualifies → `None`, and the scan records its agent stages
///    as untested rather than inventing an answer.
pub fn choose_automation_runtime(
    detections: &[RuntimeDetection],
    preferred: &str,
) -> Option<AutomationRuntimePick> {
    let find = |id: &str| detections.iter().find(|entry| entry.runtime_id == id);
    let static_id = |id: &str| {
        AUTOMATION_RUNTIME_ORDER
            .iter()
            .copied()
            .find(|candidate| *candidate == id)
    };

    // 1. The preferred default, when it can run unattended.
    if let Some(detection) = find(preferred) {
        if can_run_unattended(detection) {
            return Some(AutomationRuntimePick {
                runtime_id: static_id(preferred).unwrap_or(RUNTIME_CLAUDE_CODE),
                display_name: detection.display_name.clone(),
                fell_back: false,
                signed_in_confirmed: is_signed_in(detection),
            });
        }
    }

    // 2. The best fallback.
    let mut pick: Option<(&RuntimeDetection, bool)> = None;
    for id in AUTOMATION_RUNTIME_ORDER {
        if *id == preferred {
            continue;
        }
        let Some(detection) = find(id) else { continue };
        if !can_run_unattended(detection) {
            continue;
        }
        let signed_in = is_signed_in(detection);
        let replace = match &pick {
            None => true,
            Some((_, already_signed_in)) => signed_in && !already_signed_in,
        };
        if replace {
            pick = Some((detection, signed_in));
        }
    }
    pick.and_then(|(detection, signed_in)| {
        Some(AutomationRuntimePick {
            runtime_id: static_id(&detection.runtime_id)?,
            display_name: detection.display_name.clone(),
            fell_back: detection.runtime_id != preferred,
            signed_in_confirmed: signed_in,
        })
    })
}

/// Flags that remove an agent's approvals entirely. They remain forbidden in
/// user-configured arguments; built-in manifests may use the matching vendor
/// flag only when the user has explicitly enabled the app's Auto preference.
pub const DENIED_LAUNCH_FLAGS: &[&str] = &[
    "--dangerously-skip-permissions",
    "--allow-dangerously-skip-permissions",
    "--dangerously-bypass-approvals-and-sandbox",
    "--skip-permissions",
    "--bypass-permissions",
    "--yolo",
    "--auto-approve",
    "--no-sandbox",
    "--sandbox=danger-full-access",
    "danger-full-access",
    "bypassPermissions",
    "--allow-all",
    "--always-approve",
    "--dangerously-allow-all",
    "--skip-permissions-unsafe",
    "--trust-all-tools",
    "--yes-always",
    "--force",
    "--auto",
    "--approval-mode",
    "yolo",
];

/// The arguments a runtime is launched with: its manifest's own, then anything
/// the user configured. Empty for every built-in CLI, whose bare executable is
/// the official interactive interface, with every permission prompt and sandbox
/// default left exactly as the CLI ships them.
///
/// A discovered CLI has no manifest and nothing configurable: it launches as
/// the bare executable the machine scan found, and that is all.
pub fn launch_args(runtime_id: &str) -> Option<Vec<String>> {
    if is_discovered_runtime_id(runtime_id) {
        // Existence is re-checked by the launch path's own detection lookup;
        // a discovered CLI takes no arguments either way.
        return Some(Vec::new());
    }
    let adapter = agents::adapter(runtime_id)?;
    let user = agents::override_for(runtime_id);
    Some(adapter.launch_arguments(user.as_ref()))
}

/// Re-checks that a path is still a runnable file, immediately before launch.
pub fn verify_executable(path: &Path) -> bool {
    agents::is_executable_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{AgentOverride, AGENT_TERMINAL};
    use std::cell::RefCell;

    fn ok(stdout: &str) -> CommandOutput {
        CommandOutput {
            success: true,
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    fn failed(stderr: &str) -> CommandOutput {
        CommandOutput {
            success: false,
            stdout: String::new(),
            stderr: stderr.to_string(),
        }
    }

    /// Records every command a detection would run.
    struct Recorder {
        calls: RefCell<Vec<(String, Vec<String>)>>,
        version: CommandOutput,
        auth: CommandOutput,
    }

    impl Recorder {
        fn new(version: CommandOutput, auth: CommandOutput) -> Self {
            Self {
                calls: RefCell::new(Vec::new()),
                version,
                auth,
            }
        }

        fn run(&self, program: &Path, args: &[&str]) -> Result<CommandOutput, String> {
            self.calls.borrow_mut().push((
                program.to_string_lossy().into_owned(),
                args.iter().map(|arg| arg.to_string()).collect(),
            ));
            if args.contains(&"--version") {
                Ok(self.version.clone())
            } else {
                Ok(self.auth.clone())
            }
        }
    }

    fn detect(runtime_id: &str, version: CommandOutput, auth: CommandOutput) -> RuntimeDetection {
        let recorder = Recorder::new(version, auth);
        detect_with(
            runtime_id,
            Some(PathBuf::from("/usr/local/bin/fake")),
            &|program, args| recorder.run(program, args),
        )
        .expect("a known runtime")
    }

    #[test]
    fn the_runtime_ids_are_stable() {
        let ids: Vec<&str> = agents::manifests().iter().map(|entry| entry.id).collect();

        // The two shipped before the manifest system existed keep their ids, so
        // every saved workspace, agent run and swarm record still resolves.
        assert!(ids.starts_with(&["claude-code", "codex-cli"]));
        assert!(ids.contains(&"custom-cli"));
        assert!(ids.contains(&"terminal"));
    }

    #[test]
    fn a_missing_executable_reports_that_installation_is_required() {
        let detection = detect_with(RUNTIME_CLAUDE_CODE, None, &|_, _| {
            panic!("nothing may be executed when the runtime is not installed")
        })
        .expect("a known runtime");

        assert_eq!(
            detection.installation_status,
            RuntimeInstallationStatus::NotInstalled
        );
        assert_eq!(detection.readiness, RuntimeReadiness::InstallationRequired);
        assert_eq!(detection.executable_path, None);
        assert_eq!(detection.version, None);
        assert_eq!(detection.authentication_method_summary, None);
        assert!(detection
            .warnings
            .iter()
            .any(|w| w.contains("was not found")));
    }

    #[test]
    fn only_the_two_fixed_commands_are_ever_run() {
        let recorder = Recorder::new(ok("2.1.220 (Claude Code)"), ok(r#"{"loggedIn":true}"#));

        detect_with(
            RUNTIME_CLAUDE_CODE,
            Some(PathBuf::from("/usr/local/bin/fake")),
            &|program, args| recorder.run(program, args),
        );

        let calls = recorder.calls.borrow();
        assert_eq!(calls.len(), 2, "unexpected commands: {calls:?}");
        assert_eq!(calls[0].1, vec!["--version"]);
        assert_eq!(calls[1].1, vec!["auth", "status", "--json"]);
        // Nothing resembling a prompt, a session or a project command.
        for (_, args) in calls.iter() {
            for arg in args {
                assert!(
                    !matches!(arg.as_str(), "-p" | "--print" | "exec" | "run" | "review"),
                    "a detection command tried to start work: {arg}"
                );
            }
        }
    }

    #[test]
    fn the_codex_check_uses_its_own_status_command() {
        let recorder = Recorder::new(ok("codex-cli 0.144.1"), ok("Logged in using ChatGPT"));

        detect_with(
            RUNTIME_CODEX_CLI,
            Some(PathBuf::from("/usr/local/bin/fake")),
            &|program, args| recorder.run(program, args),
        );

        let calls = recorder.calls.borrow();
        assert_eq!(calls[1].1, vec!["login", "status"]);
    }

    /// The heart of the honesty rule: an agent whose vendor documents no
    /// status command is never asked a guessed one, and never claims sign-in.
    #[test]
    fn an_agent_without_a_documented_probe_is_only_asked_its_version() {
        for agent_id in ["gemini-cli", "opencode", "cursor-cli", "copilot-cli"] {
            let recorder = Recorder::new(ok("1.2.3"), ok("Logged in"));
            let detection = detect_with(
                agent_id,
                Some(PathBuf::from("/usr/local/bin/fake")),
                &|program, args| recorder.run(program, args),
            )
            .expect("a known runtime");

            assert_eq!(
                recorder.calls.borrow().len(),
                1,
                "{agent_id} ran more than its version command"
            );
            assert_eq!(
                detection.authentication_status,
                RuntimeAuthenticationStatus::Unsupported,
                "{agent_id} claimed a sign-in state it cannot know"
            );
            assert_eq!(detection.readiness, RuntimeReadiness::Unverified);
        }
    }

    /// A documented agent without a side-effect-free auth probe is still not
    /// reported as ready: its own first screen remains the sign-in authority.
    #[test]
    fn an_agent_without_an_auth_probe_is_never_reported_as_ready() {
        let detection = detect("kimi-cli", ok("9.9.9"), ok("Logged in"));

        assert_eq!(
            detection.installation_status,
            RuntimeInstallationStatus::Installed
        );
        assert_eq!(detection.readiness, RuntimeReadiness::Unverified);
        assert_eq!(detection.confidence, InvocationConfidence::Documented);
        assert!(detection.note.is_some(), "an unprobed agent must say why");
    }

    /// Two agents have no confirmed executable name at all, so nothing is
    /// looked up for them and nothing is run.
    #[test]
    fn an_agent_with_no_confirmed_name_looks_for_nothing() {
        for agent_id in ["windsurf", "antigravity"] {
            let manifest = agents::manifest(agent_id).expect("a known agent");
            assert!(
                manifest.executables.is_empty(),
                "{agent_id} guesses an executable name"
            );
            assert_eq!(manifest.confidence, InvocationConfidence::Unverified);
            assert_eq!(manifest.capabilities, AgentCapabilities::default());
            assert_eq!(resolve_for(agent_id), None);
        }
    }

    #[test]
    fn an_authenticated_claude_install_is_ready() {
        let detection = detect(
            RUNTIME_CLAUDE_CODE,
            ok("2.1.220 (Claude Code)"),
            ok(r#"{"loggedIn":true,"authMethod":"claude.ai"}"#),
        );

        assert_eq!(
            detection.installation_status,
            RuntimeInstallationStatus::Installed
        );
        assert_eq!(
            detection.authentication_status,
            RuntimeAuthenticationStatus::Authenticated
        );
        assert_eq!(detection.readiness, RuntimeReadiness::Ready);
        assert_eq!(detection.version.as_deref(), Some("2.1.220"));
        assert_eq!(
            detection.authentication_method_summary.as_deref(),
            Some("Claude subscription")
        );
    }

    /// The status command also prints an email, an organisation id and a
    /// subscription. None of it may survive into the payload.
    #[test]
    fn the_signed_in_account_never_reaches_the_payload() {
        let detection = detect(
            RUNTIME_CLAUDE_CODE,
            ok("2.1.220 (Claude Code)"),
            ok(r#"{
                "loggedIn": true,
                "authMethod": "claude.ai",
                "apiProvider": "firstParty",
                "email": "person@example.com",
                "orgId": "cc0b554d-7a07-421f-a24f-04bb5da09b9f",
                "orgName": "Person's Organization",
                "subscriptionType": "max"
            }"#),
        );

        let payload = serde_json::to_string(&detection).unwrap();
        for leak in [
            "person@example.com",
            "example.com",
            "cc0b554d",
            "Organization",
            "max",
            "firstParty",
        ] {
            assert!(
                !payload.contains(leak),
                "`{leak}` leaked into the detection payload: {payload}"
            );
        }
    }

    #[test]
    fn a_signed_out_claude_install_requires_authentication() {
        let detection = detect(
            RUNTIME_CLAUDE_CODE,
            ok("2.1.220 (Claude Code)"),
            ok(r#"{"loggedIn":false}"#),
        );

        assert_eq!(
            detection.authentication_status,
            RuntimeAuthenticationStatus::NotAuthenticated
        );
        assert_eq!(
            detection.readiness,
            RuntimeReadiness::AuthenticationRequired
        );
        assert_eq!(detection.authentication_method_summary, None);
        assert_eq!(detection.login_command, "claude auth login");
    }

    #[test]
    fn unreadable_authentication_output_never_claims_a_signed_in_user() {
        for auth in [ok("not json at all"), ok("{}"), ok(""), failed("boom")] {
            let detection = detect(RUNTIME_CLAUDE_CODE, ok("2.1.220"), auth);

            assert_ne!(
                detection.authentication_status,
                RuntimeAuthenticationStatus::Authenticated
            );
            assert_ne!(detection.readiness, RuntimeReadiness::Ready);
        }
    }

    #[test]
    fn codex_reports_its_sign_in_method() {
        let detection = detect(
            RUNTIME_CODEX_CLI,
            ok("codex-cli 0.144.1"),
            ok("Logged in using ChatGPT"),
        );

        assert_eq!(
            detection.authentication_status,
            RuntimeAuthenticationStatus::Authenticated
        );
        assert_eq!(
            detection.authentication_method_summary.as_deref(),
            Some("ChatGPT account")
        );
        assert_eq!(detection.readiness, RuntimeReadiness::Ready);
    }

    /// "not logged in" contains "logged in", so order matters.
    #[test]
    fn codex_not_logged_in_is_not_read_as_logged_in() {
        for text in [
            "Not logged in",
            "not logged in. Run `codex login` to sign in.",
            "You are not authenticated",
        ] {
            let detection = detect(RUNTIME_CODEX_CLI, ok("codex-cli 0.144.1"), ok(text));

            assert_eq!(
                detection.authentication_status,
                RuntimeAuthenticationStatus::NotAuthenticated,
                "misread `{text}`"
            );
            assert_eq!(
                detection.readiness,
                RuntimeReadiness::AuthenticationRequired
            );
        }
    }

    #[test]
    fn an_unrecognised_codex_status_is_never_treated_as_signed_in() {
        let detection = detect(
            RUNTIME_CODEX_CLI,
            ok("codex-cli 0.144.1"),
            ok("¯\\_(ツ)_/¯"),
        );

        assert_eq!(
            detection.authentication_status,
            RuntimeAuthenticationStatus::Unknown
        );
        // Documented CLI, runnable, sign-in unreadable: unverified, not ready.
        assert_eq!(detection.readiness, RuntimeReadiness::Unverified);
    }

    #[test]
    fn an_executable_that_will_not_run_is_invalid_rather_than_installed() {
        let recorder = Recorder::new(failed("segfault"), ok("Logged in using ChatGPT"));
        let detection = detect_with(
            RUNTIME_CODEX_CLI,
            Some(PathBuf::from("/usr/local/bin/fake")),
            &|program, args| recorder.run(program, args),
        )
        .expect("a known runtime");

        assert_eq!(
            detection.installation_status,
            RuntimeInstallationStatus::Invalid
        );
        assert_eq!(detection.readiness, RuntimeReadiness::CheckFailed);
        // The authentication check is skipped when the executable is broken.
        assert_eq!(recorder.calls.borrow().len(), 1);
        assert_eq!(
            detection.authentication_status,
            RuntimeAuthenticationStatus::Unknown
        );
    }

    /// A shell is a terminal, not a coding CLI: it is not interrogated at all.
    #[test]
    fn the_standard_terminal_is_never_asked_for_a_version() {
        let detection = detect_with(
            AGENT_TERMINAL,
            Some(PathBuf::from("/bin/zsh")),
            &|_, args| panic!("the shell was asked `{args:?}`"),
        )
        .expect("a known runtime");

        assert_eq!(
            detection.installation_status,
            RuntimeInstallationStatus::Installed
        );
        // Nothing to sign into, so nothing is unverified about it.
        assert_eq!(detection.readiness, RuntimeReadiness::Ready);
        assert_eq!(
            detection.authentication_method,
            AuthenticationMethod::NotApplicable
        );
    }

    /// The redactor treats any long alphanumeric run as an opaque key, which
    /// covers most real install paths. The path must survive intact.
    #[test]
    fn the_executable_path_is_reported_as_it_is() {
        let path = PathBuf::from("/Users/someone/.local/share/claude/versions/2.1.220");
        let recorder = Recorder::new(ok("2.1.220"), ok(r#"{"loggedIn":true}"#));

        let detection = detect_with(RUNTIME_CLAUDE_CODE, Some(path.clone()), &|program, args| {
            recorder.run(program, args)
        })
        .expect("a known runtime");

        // Canonicalize fails for a path that does not exist, so the located
        // path is kept — which is exactly what should be shown.
        assert_eq!(
            detection.executable_path.as_deref(),
            Some(path.to_string_lossy().as_ref())
        );
        assert!(!detection.executable_path.unwrap().contains("[redacted]"));
    }

    #[test]
    fn a_version_banner_that_is_not_a_version_is_dropped() {
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("   \n  "), None);
        assert_eq!(parse_version(&"x".repeat(MAX_VERSION_CHARS + 1)), None);
    }

    /// Both CLIs wrap the number in their own banner; the runtime's name is
    /// already shown beside it, so only the version itself is kept.
    #[test]
    fn the_version_is_read_out_of_each_banner() {
        for (banner, expected) in [
            ("2.1.220 (Claude Code)\nextra\n", "2.1.220"),
            ("codex-cli 0.144.1", "0.144.1"),
            ("v1.2.3-beta.4", "1.2.3-beta.4"),
            ("cli version 10.0.1 (build 99)", "10.0.1"),
            // Nothing version-shaped: keep the line rather than invent one.
            ("nightly build", "nightly build"),
        ] {
            assert_eq!(
                parse_version(banner).as_deref(),
                Some(expected),
                "misread `{banner}`"
            );
        }
    }

    #[test]
    fn a_secret_printed_by_a_cli_is_redacted_out_of_the_version() {
        let version = parse_version("v1 token=sk-proj-abcd1234efgh5678ijkl").unwrap();

        assert!(!version.contains("sk-proj-abcd1234"));
        assert!(version.contains("[redacted]"));
    }

    #[test]
    fn command_output_is_bounded() {
        let capped = cap(&"a".repeat(MAX_OUTPUT_CHARS * 2));

        assert_eq!(capped.chars().count(), MAX_OUTPUT_CHARS);
    }

    #[test]
    fn every_runtime_declares_what_it_can_do() {
        for manifest in agents::manifests() {
            assert!(!manifest.display_name.is_empty());
            assert!(!manifest.icon_key.is_empty());
            assert!(manifest.documentation_url.starts_with("https://"));
            assert!(!manifest.output_formats.is_empty());
            // A version check is either `--version` or nothing at all.
            assert!(
                manifest.version_args.is_empty() || manifest.version_args.contains(&"--version"),
                "{} asks for a version in an unexpected way",
                manifest.id
            );
            // A sign-in probe implies a sign-in command to show the user.
            if manifest.auth_probe.is_some() {
                assert!(
                    manifest.login_command.is_some(),
                    "{} probes sign-in but offers no way to sign in",
                    manifest.id
                );
            }
            // Structured output is a promise this app keeps in code.
            if manifest.capabilities.structured_output {
                assert!(manifest.output_formats.contains(&OutputFormat::StreamJson));
            }
        }
    }

    /// The renderer calls detection with no arguments at all. Every executable
    /// name and every detection argument is a compile-time constant, and none
    /// of them looks like a shell fragment.
    #[test]
    fn nothing_executable_is_configurable_by_the_renderer() {
        for manifest in agents::manifests() {
            for name in manifest.executables {
                assert!(
                    !name.contains(['/', '\\', ';', '&', '|', '$', '`', ' ']),
                    "`{name}` is not a bare executable name"
                );
            }
            let probe_args = manifest.auth_probe.map(|probe| probe.args).unwrap_or(&[]);
            for arg in manifest
                .version_args
                .iter()
                .chain(probe_args.iter())
                .chain(manifest.launch_args.iter())
            {
                assert!(
                    !arg.contains(['/', '\\', ';', '&', '|', '$', '`']),
                    "a detection argument looks like a shell fragment: {arg}"
                );
            }
        }
    }

    /// No manifest ships a flag that would remove an agent's own approvals.
    #[test]
    fn no_manifest_bypasses_an_agents_permissions() {
        for manifest in agents::manifests() {
            for arg in manifest.launch_args {
                assert!(
                    !DENIED_LAUNCH_FLAGS.contains(arg),
                    "{} launches with {arg}",
                    manifest.id
                );
            }
        }
    }

    /// A stored override extends what a launch would run rather than replacing
    /// it — the whole point of letting arguments be edited. Read through the
    /// adapter rather than the process-wide cache, which other tests share.
    #[test]
    fn a_stored_override_extends_the_official_invocation() {
        let user = AgentOverride {
            agent_id: AGENT_TERMINAL.to_string(),
            args: vec!["--no-rcs".to_string()],
            ..Default::default()
        };
        let adapter = agents::adapter(AGENT_TERMINAL).expect("a known agent");

        assert_eq!(
            adapter.launch_arguments(Some(&user)),
            vec!["-l".to_string(), "--no-rcs".to_string()]
        );
        assert_eq!(launch_args(RUNTIME_CODEX_CLI), Some(Vec::new()));
    }

    #[test]
    fn an_unknown_runtime_has_no_arguments_and_no_detection() {
        assert_eq!(launch_args("not-a-runtime"), None);
        assert_eq!(detect_one("not-a-runtime"), None);
    }

    #[test]
    fn detection_cache_reuses_results_until_invalidated() {
        let mut cache = RuntimeDetectionCache::default();
        let mut all_calls = 0;
        let all = cache.all_or_detect(|| {
            all_calls += 1;
            vec![RuntimeDetection::fixture(
                RUNTIME_CLAUDE_CODE,
                RuntimeReadiness::Ready,
            )]
        });
        let same = cache.all_or_detect(|| panic!("cached detection ran again"));
        assert_eq!(all_calls, 1);
        assert_eq!(same, all);
        assert_eq!(
            cache.one_or_detect(RUNTIME_CLAUDE_CODE, || panic!("all-cache lookup ran again")),
            Some(all[0].clone())
        );

        cache.invalidate();
        let mut one_calls = 0;
        assert_eq!(
            cache.one_or_detect(RUNTIME_CLAUDE_CODE, || {
                one_calls += 1;
                Some(RuntimeDetection::fixture(
                    RUNTIME_CLAUDE_CODE,
                    RuntimeReadiness::Ready,
                ))
            }),
            Some(RuntimeDetection::fixture(
                RUNTIME_CLAUDE_CODE,
                RuntimeReadiness::Ready,
            ))
        );
        cache.one_or_detect(RUNTIME_CLAUDE_CODE, || panic!("one-cache lookup ran again"));
        assert_eq!(one_calls, 1);
    }

    #[test]
    fn invalidation_exposes_an_auth_flip_to_the_next_detection() {
        let mut cache = RuntimeDetectionCache::default();
        let signed_out = cache.all_or_detect(|| {
            vec![RuntimeDetection::fixture(
                RUNTIME_CLAUDE_CODE,
                RuntimeReadiness::AuthenticationRequired,
            )]
        });
        assert_eq!(
            signed_out[0].readiness,
            RuntimeReadiness::AuthenticationRequired
        );
        assert_eq!(
            cache
                .one_or_detect(RUNTIME_CLAUDE_CODE, || panic!("all-cache lookup ran again"))
                .expect("cached Claude detection")
                .readiness,
            RuntimeReadiness::AuthenticationRequired
        );

        cache.invalidate();
        let signed_in = cache.all_or_detect(|| {
            vec![RuntimeDetection::fixture(
                RUNTIME_CLAUDE_CODE,
                RuntimeReadiness::Ready,
            )]
        });
        assert_eq!(signed_in[0].readiness, RuntimeReadiness::Ready);
        assert_eq!(
            cache
                .one_or_detect(RUNTIME_CLAUDE_CODE, || {
                    panic!("refreshed all-cache lookup ran again")
                })
                .expect("refreshed Claude detection")
                .readiness,
            RuntimeReadiness::Ready
        );
    }

    #[test]
    fn detection_on_this_machine_never_panics() {
        // Whatever is or is not installed here, detection must return cleanly.
        let detections = detect_all();

        assert!(detections.len() >= agents::manifests().len());
        for detection in detections {
            assert!(!detection.runtime_id.is_empty());
            assert!(!detection.checked_at.is_empty());
            if detection.installation_status == RuntimeInstallationStatus::NotInstalled {
                assert_eq!(detection.readiness, RuntimeReadiness::InstallationRequired);
            }
        }
    }

    #[test]
    fn discovered_runtime_ids_slug_and_prefix() {
        assert_eq!(discovered_runtime_id("ccr"), "cli-ccr");
        assert_eq!(discovered_runtime_id("My Tool"), "cli-my-tool");
        assert_eq!(discovered_runtime_id("c++"), "cli-c--");
        assert!(is_discovered_runtime_id("cli-ccr"));
        assert!(!is_discovered_runtime_id("claude-code"));
        assert!(!is_discovered_runtime_id("custom-cli"));
    }

    #[test]
    fn discovered_entries_are_launchable_and_unverified() {
        // Every discovered CLI reports as installed-and-unverified so the swarm
        // can offer it, and claims no capability beyond a terminal pane.
        for detection in detect_discovered() {
            assert!(detection.discovered, "discovered flag must be set");
            assert_eq!(
                detection.installation_status,
                RuntimeInstallationStatus::Installed
            );
            assert_eq!(detection.readiness, RuntimeReadiness::Unverified);
            assert_eq!(detection.confidence, InvocationConfidence::Unverified);
            assert!(detection.executable_path.is_some());
            assert!(!detection.capabilities.headless);
            assert!(detection.capabilities.interactive_pty);
            assert!(is_discovered_runtime_id(&detection.runtime_id));
        }
    }

    #[test]
    fn discovered_clis_never_shadow_a_manifest_agent() {
        let manifest_ids: std::collections::BTreeSet<&str> =
            agents::manifests().iter().map(|entry| entry.id).collect();
        let manifest_executable_ids: std::collections::BTreeSet<String> = agents::manifests()
            .iter()
            .flat_map(|entry| entry.executables.iter())
            .map(|name| discovered_runtime_id(name))
            .collect();
        for detection in detect_discovered() {
            assert!(
                !manifest_ids.contains(detection.runtime_id.as_str()),
                "discovered id must not collide with a manifest id"
            );
            assert!(
                !manifest_executable_ids.contains(&detection.runtime_id),
                "a manifest executable must not be re-reported as discovered"
            );
        }
    }

    #[test]
    fn launch_args_for_a_discovered_cli_is_the_bare_executable() {
        assert_eq!(launch_args("cli-anything-here"), Some(Vec::new()));
        assert_eq!(launch_args("not-a-runtime"), None);
    }

    /* --- the ProofCheck automation runtime picker --- */

    fn fixture(runtime_id: &str, readiness: RuntimeReadiness) -> RuntimeDetection {
        RuntimeDetection::fixture(runtime_id, readiness)
    }

    #[test]
    fn the_preferred_runtime_wins_when_ready() {
        let detections = vec![
            fixture(RUNTIME_CLAUDE_CODE, RuntimeReadiness::Ready),
            fixture(RUNTIME_CODEX_CLI, RuntimeReadiness::Ready),
        ];
        let pick = choose_automation_runtime(&detections, RUNTIME_CLAUDE_CODE).unwrap();
        assert_eq!(pick.runtime_id, RUNTIME_CLAUDE_CODE);
        assert!(!pick.fell_back);
        assert!(pick.signed_in_confirmed);
    }

    #[test]
    fn a_missing_claude_falls_back_to_codex() {
        let detections = vec![
            fixture(RUNTIME_CLAUDE_CODE, RuntimeReadiness::InstallationRequired),
            fixture(RUNTIME_CODEX_CLI, RuntimeReadiness::Ready),
        ];
        let pick = choose_automation_runtime(&detections, RUNTIME_CLAUDE_CODE).unwrap();
        assert_eq!(pick.runtime_id, RUNTIME_CODEX_CLI);
        assert!(pick.fell_back);
    }

    #[test]
    fn a_signed_out_claude_falls_back_too() {
        let detections = vec![
            fixture(
                RUNTIME_CLAUDE_CODE,
                RuntimeReadiness::AuthenticationRequired,
            ),
            fixture(RUNTIME_CODEX_CLI, RuntimeReadiness::Ready),
        ];
        let pick = choose_automation_runtime(&detections, RUNTIME_CLAUDE_CODE).unwrap();
        assert_eq!(pick.runtime_id, RUNTIME_CODEX_CLI);
        assert!(pick.fell_back);
    }

    #[test]
    fn an_unverified_claude_still_wins() {
        // No documented status command ≠ signed out. The CLI answers the
        // question itself at its first prompt.
        let mut claude = fixture(RUNTIME_CLAUDE_CODE, RuntimeReadiness::Ready);
        claude.readiness = RuntimeReadiness::Unverified;
        claude.authentication_status = RuntimeAuthenticationStatus::Unknown;
        let detections = vec![claude, fixture(RUNTIME_CODEX_CLI, RuntimeReadiness::Ready)];
        let pick = choose_automation_runtime(&detections, RUNTIME_CLAUDE_CODE).unwrap();
        assert_eq!(pick.runtime_id, RUNTIME_CLAUDE_CODE);
        assert!(!pick.fell_back);
        assert!(!pick.signed_in_confirmed);
    }

    #[test]
    fn no_runnable_runtime_is_none() {
        let detections = vec![
            fixture(RUNTIME_CLAUDE_CODE, RuntimeReadiness::InstallationRequired),
            fixture(RUNTIME_CODEX_CLI, RuntimeReadiness::AuthenticationRequired),
        ];
        assert!(choose_automation_runtime(&detections, RUNTIME_CLAUDE_CODE).is_none());
    }
}
