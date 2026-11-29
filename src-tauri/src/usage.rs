//! Provider quota readouts for the status bar's usage cluster.
//!
//! ## Only what a provider actually writes down
//!
//! Every number here is copied from something the CLI itself recorded. Nothing
//! in this module estimates, extrapolates or averages: a fabricated quota is a
//! number someone will plan their afternoon around, and being wrong is worse
//! than being absent. When a provider has no readable source the command
//! returns `None` and the meter renders a dash with the reason.
//!
//! ## Which providers have a source, as of this writing
//!
//! - **Codex** — yes. Each session rollout at
//!   `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` carries `token_count`
//!   events whose `rate_limits` block holds `used_percent`, `window_minutes`
//!   and an absolute `resets_at`. That is what this module reads.
//! - **Claude Code** — not at rest, but it *hands* its quota to a status line.
//!   Checked, not assumed: the transcripts under `~/.claude/projects` record
//!   per-message token usage but no quota; `~/.claude.json` holds settings and
//!   cached feature flags but no percentage; and `claude -p --output-format
//!   json` returns cost and tokens only. What it does do is pass
//!   `rate_limits.five_hour` and `rate_limits.seven_day` — each a
//!   `used_percentage` and a `resets_at` — to whatever `statusLine` command is
//!   configured, every turn. So FlagForge AI asks for one. See below.
//! - **Grok Build** — yes. Grok's authenticated client records a billing event
//!   in `~/.grok/logs/unified.jsonl` with `creditUsagePercent` and the current
//!   billing-period end. This module reads only those quota fields; it never
//!   opens Grok's credential store.
//! - **Kimi** — no. `~/.kimi-code` holds config, credentials and session logs,
//!   none of which carry quota state.
//!
//! ## Asking Claude Code for its usage, without taking over the machine
//!
//! The obvious way to get that payload is to put a `statusLine` in the user's
//! `~/.claude/settings.json`. This module does not do that, and the choice is
//! deliberate: that file is shared with every other tool the user runs, it
//! frequently already holds somebody else's status line, and a change there
//! outlives the app that made it. So instead FlagForge AI passes `--settings`
//! when *it* launches a Claude pane. The setting lives for that process and no
//! other, and a machine that never runs FlagForge AI is untouched.
//!
//! Two consequences worth knowing:
//!
//! - Usage is recorded only while a Claude pane runs inside FlagForge AI. Between
//!   sessions the number ages, which is why every reading carries the instant it
//!   was captured and the meter's tooltip says so.
//! - `--settings` layers over the user's own, so FlagForge AI's status line
//!   replaces theirs inside those panes. Rather than leave the pane blank, the
//!   generated script hands the same payload to the command they already had —
//!   read from whichever settings file that launch will actually use.
//!
//! What lands on disk is Claude Code's own status payload: working directory,
//! model, cost, context size and the quota block. No message content and no
//! credentials — the status line is never given any. It sits in FlagForge AI's
//! data folder, owner-readable only, replaced on every turn.
//!
//! ## How the number reaches the bar
//!
//! These sources are written as a side effect of ordinary work — Claude Code's
//! status line runs every turn, Codex appends a `token_count` event to its
//! rollout every request, and Grok refreshes its billing event — so the quota
//! moves while someone is watching it. A poll on a timer would therefore show a
//! number that is right on average and wrong at the moment it matters, which is
//! the moment a run has just eaten into the window.
//!
//! So `source_stamp` exists beside `provider_usage`: one `stat` per provider,
//! cheap enough to ask every second, and the parse only happens when the answer
//! moves. `lib.rs` runs that loop and pushes each new reading to every window.
//!
//! Adding a provider is a new arm in `provider_usage` plus its `read` in
//! `usage.ts` — and an entry in `WATCHED_PROVIDERS` and `source_stamp` if its
//! source is a file, which is what makes the meter live rather than polled.
//!
//! Never read credentials. These readouts need quota state only.

use std::cmp::Reverse;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// How many rollout files back to look before giving up.
///
/// The newest file is usually the answer. A handful more covers the case where
/// the latest session died before its first `token_count` event.
const MAX_FILES_SCANNED: usize = 12;

/// How many date directories to descend into while collecting those files.
const MAX_DAYS_SCANNED: usize = 8;

/// How much of a rollout's tail is read looking for its last quota event.
///
/// Rollouts are not small — they carry every message of a session, and one on
/// this machine ran to 230 MB — while quota only moves forward, so the reading
/// worth having is always near the end. Reading a bounded tail keeps a poll
/// that happens every minute off the critical path of the largest file on disk.
/// Codex writes a `token_count` event after every turn, so a tail this size
/// misses one only if a single trailing payload is bigger than all of it, in
/// which case the next rollout back answers instead.
const TAIL_BYTES: u64 = 8 * 1024 * 1024;

/// How much is read on the first attempt.
///
/// Almost always enough, and it matters because a live rollout is appended to
/// constantly: the watcher notices every one of those writes, and paying 8 MB
/// of read and copy per second to re-find a quota event that sits in the last
/// few lines would be a poor trade for a status bar. When this much does not
/// contain one, the full tail is read and nothing is lost but the first look.
const RECENT_TAIL_BYTES: u64 = 256 * 1024;

/// One provider's quota report, exactly as the provider recorded it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageSample {
    /// Every window the provider reported, session-length window first.
    ///
    /// All of them, not just the tightest: the status bar draws the first as
    /// its bar and says the rest beside it, and the usage panel lists each one.
    /// Which window matters depends on what the person is about to start, so
    /// choosing for them here would be editorialising.
    pub windows: Vec<UsageWindow>,
    /// When the provider wrote this reading, ISO-8601.
    ///
    /// A quota read from a file is as old as the last time that CLI ran, so the
    /// UI can say how old rather than implying the number is live.
    pub captured_at: Option<String>,
}

/// One quota window inside a provider's report.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    /// The provider's own name for the window — "five_hour", "seven_day",
    /// "seven_day_opus", "primary". Passed through untranslated so the UI can
    /// label windows this module has never heard of.
    pub key: String,
    /// 0–100. Copied from the provider, only clamped to what a bar can draw.
    pub percent_used: f64,
    /// Unix seconds at which the window resets, when the provider says.
    pub resets_at: Option<i64>,
    /// Length of the window the percentage covers, in minutes.
    pub window_minutes: Option<u64>,
}

/// The newest quota reading for a provider, or `None` when it has no source.
pub fn provider_usage(provider_id: &str) -> Option<UsageSample> {
    match provider_id {
        crate::agents::AGENT_CODEX_CLI => codex_usage(&codex_sessions_dir()?),
        crate::agents::AGENT_CLAUDE_CODE => claude_usage(&captured_status_path(&capture_root()?)),
        crate::agents::AGENT_GROK_BUILD => grok_usage(&grok_logs_path()?),
        // Kimi writes no quota anywhere. See the module docs.
        _ => None,
    }
}

/// The providers whose quota lands in a file, so a change to it can be noticed.
///
/// Kimi is absent for the same reason its meter shows a dash: it records no
/// quota anywhere. A provider listed here gets a live meter; one that is not
/// still reads correctly, just only when something asks.
pub const WATCHED_PROVIDERS: [&str; 3] = [
    crate::agents::AGENT_CLAUDE_CODE,
    crate::agents::AGENT_CODEX_CLI,
    crate::agents::AGENT_GROK_BUILD,
];

/// Enough of a file to tell that it has been written to since last look.
///
/// Deliberately not a parse. Providers write their quota as a side effect of
/// ordinary work — Claude Code every turn, Codex every request, Grok when it
/// refreshes billing — so noticing the write has to cost about as much as
/// ignoring it. This is two numbers from one `stat`; the tail read only happens
/// once they move.
///
/// Length as well as mtime because a rollout is appended to, and an append
/// inside the same filesystem timestamp tick would otherwise read as no change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceStamp {
    modified: SystemTime,
    len: u64,
}

/// The stamp of the file `provider_usage` would read for this provider.
///
/// `None` when the provider has no source, or has one that nothing has written
/// yet — which is a stable answer, not an error, and so compares equal to
/// itself tick after tick.
pub fn source_stamp(provider_id: &str) -> Option<SourceStamp> {
    let path = match provider_id {
        // Whichever rollout was written to most recently: that is the file a
        // live Codex session is appending its quota to.
        crate::agents::AGENT_CODEX_CLI => {
            newest_rollouts(&codex_sessions_dir()?).into_iter().next()
        }
        crate::agents::AGENT_CLAUDE_CODE => Some(captured_status_path(&capture_root()?)),
        crate::agents::AGENT_GROK_BUILD => Some(grok_logs_path()?),
        _ => None,
    }?;
    stamp_of(&path)
}

/// One file's stamp. `None` when it does not exist, which is a stable answer.
pub fn stamp_of(path: &Path) -> Option<SourceStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(SourceStamp {
        modified: meta.modified().ok()?,
        len: meta.len(),
    })
}

fn codex_sessions_dir() -> Option<PathBuf> {
    let selected = crate::accounts::active_config_home(crate::agents::AGENT_CODEX_CLI)
        .map(|(_, directory)| directory);
    let default = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".codex")));
    codex_sessions_dir_in(selected, default)
}

fn codex_sessions_dir_in(selected: Option<PathBuf>, default: Option<PathBuf>) -> Option<PathBuf> {
    selected.or(default).map(|home| home.join("sessions"))
}

fn grok_logs_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".grok/logs/unified.jsonl"))
}

/// Walks rollouts newest-first and returns the first quota reading found.
fn codex_usage(sessions: &Path) -> Option<UsageSample> {
    newest_rollouts(sessions)
        .into_iter()
        .find_map(|path| last_rate_limit(&path))
}

/// Subdirectories, newest name first.
///
/// The date layout is zero-padded, so sorting the names sorts the dates and no
/// `stat` is needed to walk a year of sessions in the right order.
fn subdirs_desc(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs.reverse();
    dirs
}

/// The most recently written rollout files, newest first.
///
/// Directories are walked newest-date-first so a machine with a year of history
/// costs a few small listings, then the candidates are ordered by mtime — the
/// freshest quota lives in whichever session was last written to, which is not
/// always the one with the latest name.
fn newest_rollouts(sessions: &Path) -> Vec<PathBuf> {
    let mut days: Vec<PathBuf> = Vec::new();
    'years: for year in subdirs_desc(sessions) {
        for month in subdirs_desc(&year) {
            days.extend(subdirs_desc(&month));
            if days.len() >= MAX_DAYS_SCANNED {
                break 'years;
            }
        }
    }

    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    for day in days.into_iter().take(MAX_DAYS_SCANNED) {
        for entry in fs::read_dir(&day).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let Ok(modified) = meta.modified() else {
                continue;
            };
            files.push((modified, path));
        }
    }

    files.sort_by_key(|(modified, _)| Reverse(*modified));
    files
        .into_iter()
        .take(MAX_FILES_SCANNED)
        .map(|(_, path)| path)
        .collect()
}

/// The last usable `rate_limits` block in one rollout.
///
/// Scanned from the end because quota only moves forward: the last line that
/// carries one is the freshest thing the file knows. Lines that fail to parse,
/// or that carry a block with no populated window, are stepped over rather than
/// ending the scan — Codex emits `"primary": null` placeholders under some
/// plans, and one of those must not mask a real reading above it.
fn last_rate_limit(path: &Path) -> Option<UsageSample> {
    // The near tail first, because it answers this in every ordinary case and
    // the far tail costs megabytes. A file shorter than the near tail is read
    // whole by the first pass, so the second finds the same bytes and the same
    // nothing — which is the answer either way.
    rate_limit_in_tail(path, RECENT_TAIL_BYTES).or_else(|| rate_limit_in_tail(path, TAIL_BYTES))
}

/// The last usable `rate_limits` block within the final `limit` bytes.
fn rate_limit_in_tail(path: &Path, limit: u64) -> Option<UsageSample> {
    let text = read_tail(path, limit)?;
    for line in text.lines().rev() {
        if !line.contains("\"rate_limits\"") {
            continue;
        }
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let Some(limits) = event.pointer("/payload/rate_limits") else {
            continue;
        };
        // Codex reports up to two windows, and both are kept in the order the
        // provider ranks them — primary is the session-length window.
        let windows: Vec<UsageWindow> = ["primary", "secondary"]
            .into_iter()
            .filter_map(|key| Some((key, limits.get(key)?)))
            .filter_map(|(key, value)| window(key, value))
            .collect();
        if !windows.is_empty() {
            let captured_at = event
                .get("timestamp")
                .and_then(|value| value.as_str())
                .map(str::to_string);
            return Some(UsageSample {
                windows,
                captured_at,
            });
        }
    }
    None
}

/// The last `limit` bytes of a file, as whole lines.
///
/// A seek lands mid-line, and half a JSON object parses as nothing, so the
/// leading fragment is dropped. Bytes that are not valid UTF-8 are replaced
/// rather than failing the read — a rollout is a log, and one mangled character
/// in a message payload must not cost the quota reading at the end of it.
fn read_tail(path: &Path, limit: u64) -> Option<String> {
    let mut file = fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let from = length.saturating_sub(limit);
    file.seek(SeekFrom::Start(from)).ok()?;

    let mut bytes = Vec::with_capacity(length.saturating_sub(from) as usize);
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();

    if from == 0 {
        return Some(text);
    }
    // Everything before the first newline is the tail of a line we did not read
    // the start of.
    text.find('\n').map(|first| text[first + 1..].to_string())
}

/* --- Grok Build, from its own billing log ------------------------------- */

/// Grok writes many kinds of diagnostic events to this file. Only the billing
/// event carries an account allowance, so unrelated log records are ignored.
const GROK_BILLING_EVENT: &str = "billing: fetched credits config";
const GROK_BILLING_TAIL_BYTES: u64 = 2 * 1024 * 1024;

/// The last account-level allowance Grok recorded locally.
///
/// This is deliberately a file reader, not a second billing client. Grok has
/// already authenticated and fetched this data itself; FlagForge AI only reads
/// the two quota fields needed to draw the weekly meter and the event timestamp
/// needed to tell the user how fresh it is.
fn grok_usage(log: &Path) -> Option<UsageSample> {
    let text = read_tail(log, GROK_BILLING_TAIL_BYTES)?;
    text.lines().rev().find_map(|line| {
        if !line.contains(GROK_BILLING_EVENT) {
            return None;
        }
        let event: serde_json::Value = serde_json::from_str(line).ok()?;
        if event.get("msg").and_then(|value| value.as_str()) != Some(GROK_BILLING_EVENT) {
            return None;
        }
        let config = event.pointer("/ctx/config")?;
        let percent = config.get("creditUsagePercent")?.as_f64()?;
        if !percent.is_finite() {
            return None;
        }

        let start_millis = config
            .get("billingPeriodStart")
            .and_then(|value| value.as_str())
            .and_then(crate::token_activity::parse_rfc3339);
        let end_millis = config
            .get("billingPeriodEnd")
            .and_then(|value| value.as_str())
            .and_then(crate::token_activity::parse_rfc3339);
        let window_minutes = match (start_millis, end_millis) {
            (Some(start), Some(end)) if end > start => u64::try_from((end - start) / 60_000).ok(),
            _ => None,
        };

        Some(UsageSample {
            // The UI already knows how to render `seven_day` as a weekly
            // window, and this keeps Grok's period consistent with Claude's.
            windows: vec![UsageWindow {
                key: "seven_day".to_string(),
                percent_used: percent.clamp(0.0, 100.0),
                resets_at: end_millis.and_then(|millis| millis.checked_div(1_000)),
                window_minutes,
            }],
            captured_at: event
                .get("ts")
                .and_then(|value| value.as_str())
                .map(str::to_string),
        })
    })
}

/* --- Claude Code, via a status line of our own ---------------------------
 *
 * Mirrors `accounts.rs`: the app-data root is published once at startup so the
 * launch path can reach it without an `AppHandle`. */

/// Where FlagForge AI keeps its own files. `None` before startup publishes it.
static CAPTURE_ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Names FlagForge AI owns inside its capture folder.
const CAPTURE_DIR: &str = "usage";
const STATUS_LINE_SCRIPT: &str = "claude-statusline.sh";
const STATUS_LINE_SETTINGS: &str = "claude-settings.json";
const STATUS_LINE_DELEGATE: &str = "claude-delegate.sh";
const CAPTURED_STATUS: &str = "claude-status.json";

/// The status line FlagForge AI asks Claude Code to run.
///
/// Every path it touches is derived from `$0`, so nothing about the install
/// location is baked into the text and a data folder with a space in its name —
/// which is every macOS install — needs no quoting here.
///
/// It captures first and delegates second, so a status line that fails, hangs
/// or is deleted cannot cost the reading. `exit 0` for the same reason: Claude
/// Code should never see this as a failing command.
const STATUS_LINE_BODY: &str = r#"#!/bin/sh
# Written by FlagForge AI, and rewritten whenever it launches a Claude Code pane.
#
# Claude Code hands its status line a JSON payload that includes the usage this
# machine has left. FlagForge AI keeps a copy of that payload next to this script
# so its status bar can show the number, then passes the payload on to the
# status line that was already configured, so this pane looks the way it always
# did. Nothing here is sent anywhere.
#
# Deleting this file only costs FlagForge AI the Claude Code meter.
dir=$(dirname "$0")
payload=$(cat)

printf '{"capturedAt":"%s","payload":%s}' \
  "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$payload" >"$dir/claude-status.json.part" 2>/dev/null &&
  mv "$dir/claude-status.json.part" "$dir/claude-status.json" 2>/dev/null

if [ -s "$dir/claude-delegate.sh" ]; then
  printf '%s' "$payload" | /bin/sh "$dir/claude-delegate.sh"
fi
exit 0
"#;

/// Publishes the folder FlagForge AI may write to. Called once, at startup.
pub fn publish_capture_root(root: &Path) {
    if let Ok(mut stored) = CAPTURE_ROOT.write() {
        *stored = Some(root.join(CAPTURE_DIR));
    }
}

fn capture_root() -> Option<PathBuf> {
    let root = CAPTURE_ROOT.read().ok()?.clone()?;
    let home = crate::accounts::active_config_home(crate::agents::AGENT_CLAUDE_CODE)
        .map(|(_, directory)| directory);
    Some(claude_capture_root_in(&root, home.as_deref()))
}

fn claude_capture_root_in(default: &Path, config_home: Option<&Path>) -> PathBuf {
    config_home.map_or_else(|| default.to_path_buf(), |home| home.join(CAPTURE_DIR))
}

fn captured_status_path(root: &Path) -> PathBuf {
    root.join(CAPTURED_STATUS)
}

/// The arguments that make one Claude Code launch report its usage.
///
/// `None` whenever anything is not in place — no published root, an unwritable
/// folder, a path a shell command cannot name. A launch is never blocked by
/// this: the pane opens without the flag and the meter keeps its dash.
pub fn claude_status_line_supported() -> bool {
    // The generated status line is a POSIX shell script. Windows Claude Code
    // sessions must not receive a settings override that points at `/bin/sh`.
    !cfg!(windows)
}

pub fn claude_launch_args() -> Option<Vec<String>> {
    launch_args_in(&capture_root()?)
}

/// The published root is a process-wide static, so the decision itself takes
/// the folder — which is what lets it be tested without one.
fn launch_args_in(root: &Path) -> Option<Vec<String>> {
    let settings = install_status_line(root).ok()?;
    Some(vec![
        "--settings".to_string(),
        settings.to_str()?.to_string(),
    ])
}

/// Writes the script, the settings that point at it, and the delegate.
///
/// Rewritten on every launch rather than once: the user may have changed their
/// own status line since, and FlagForge AI's own path changes between a dev build
/// and an installed one.
fn install_status_line(root: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(root).map_err(|error| format!("{error}"))?;

    let script = root.join(STATUS_LINE_SCRIPT);
    write_private(&script, STATUS_LINE_BODY.as_bytes(), 0o700)?;

    // Whatever status line this launch would otherwise have run, so the pane
    // keeps it. Held in its own file so the command never has to survive being
    // quoted into another one.
    let delegate = root.join(STATUS_LINE_DELEGATE);
    let existing = existing_status_line(&script).unwrap_or_default();
    write_private(&delegate, existing.as_bytes(), 0o700)?;

    let settings = root.join(STATUS_LINE_SETTINGS);
    let command = shell_quote(script.to_str().ok_or("the script path is not text")?);
    let body = serde_json::json!({
        "statusLine": { "type": "command", "command": command }
    });
    write_private(&settings, body.to_string().as_bytes(), 0o600)?;
    Ok(settings)
}

/// The `statusLine.command` the launch would have used, if there is one.
///
/// Read from the same config home the launch runs under, because an active
/// FlagForge AI account moves `CLAUDE_CONFIG_DIR` and with it the settings file
/// that would have applied.
fn existing_status_line(ours: &Path) -> Option<String> {
    let home = match crate::accounts::active_config_home(crate::agents::AGENT_CLAUDE_CODE) {
        Some((_, directory)) => directory,
        None => PathBuf::from(std::env::var_os("HOME")?).join(".claude"),
    };
    status_line_in(&home.join("settings.json"), ours)
}

/// The status line one settings file configures, unless it is already ours.
///
/// Takes the file rather than finding it, because `HOME` is process-wide and a
/// test that moved it would race every other test in the binary.
fn status_line_in(settings: &Path, ours: &Path) -> Option<String> {
    let text = fs::read_to_string(settings).ok()?;
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    let command = settings.pointer("/statusLine/command")?.as_str()?;
    // Our own script, reached through a settings file that already points at
    // it. Delegating would loop. Matched on the whole path, never on the file
    // name: this user's own status line is a *different* `claude-statusline.sh`
    // under `~/.orca`, and a name match silently threw it away.
    if command.contains(&*ours.to_string_lossy()) {
        return None;
    }
    Some(command.to_string())
}

/// Writes a file only its owner can read, replacing whatever was there.
fn write_private(path: &Path, contents: &[u8], mode: u32) -> Result<(), String> {
    fs::write(path, contents).map_err(|error| format!("{error}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(|error| format!("{error}"))?;
    }
    Ok(())
}

/// One shell word, safe to drop into a command string.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r#"'\''"#))
}

/// The captured payload's quota block, if a Claude pane has written one.
///
/// Every window in the block is kept, not just the ones this module knows the
/// names of: alongside `five_hour` and `seven_day`, Max plans carry weekly
/// windows scoped to one model — `seven_day_opus` today, whatever tier ships
/// next tomorrow — and inventing a whitelist here would silently drop them.
/// Anything shaped like a window (an object with a `used_percentage`) is one.
fn claude_usage(status: &Path) -> Option<UsageSample> {
    let text = fs::read_to_string(status).ok()?;
    let captured: serde_json::Value = serde_json::from_str(&text).ok()?;
    let limits = captured.pointer("/payload/rate_limits")?.as_object()?;

    let mut windows: Vec<UsageWindow> = limits
        .iter()
        .filter_map(|(key, value)| {
            let percent = value.get("used_percentage")?.as_f64()?;
            if !percent.is_finite() {
                return None;
            }
            Some(UsageWindow {
                key: key.clone(),
                percent_used: percent.clamp(0.0, 100.0),
                resets_at: value.get("resets_at").and_then(|value| value.as_i64()),
                // Claude Code names its windows rather than measuring them, so
                // the length comes from the name. A model-scoped weekly is
                // still a week long.
                window_minutes: claude_window_minutes(key),
            })
        })
        .collect();
    if windows.is_empty() {
        return None;
    }
    // Session window first, the plain weekly second, model windows after —
    // the order the bar reads them out in. The sort is stable, so windows this
    // module cannot rank keep the payload's own order.
    windows.sort_by_key(|window| match window.key.as_str() {
        "five_hour" => 0,
        "seven_day" => 1,
        _ => 2,
    });

    let captured_at = captured
        .get("capturedAt")
        .and_then(|value| value.as_str())
        .map(str::to_string);
    Some(UsageSample {
        windows,
        captured_at,
    })
}

/// What a Claude Code window's name says about its length.
fn claude_window_minutes(key: &str) -> Option<u64> {
    if key == "five_hour" {
        return Some(300);
    }
    if key.starts_with("seven_day") {
        return Some(10_080);
    }
    None
}

/// One window of a Codex `rate_limits` block, or `None` without a percentage.
fn window(key: &str, value: &serde_json::Value) -> Option<UsageWindow> {
    let percent = value.get("used_percent")?.as_f64()?;
    if !percent.is_finite() {
        return None;
    }
    Some(UsageWindow {
        key: key.to_string(),
        percent_used: percent.clamp(0.0, 100.0),
        resets_at: value.get("resets_at").and_then(|value| value.as_i64()),
        window_minutes: value.get("window_minutes").and_then(|value| value.as_u64()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A rollout tree under a temp root, so tests never touch a real `~/.codex`.
    fn rollout(root: &Path, day: &str, name: &str, lines: &[&str]) -> PathBuf {
        let dir = root.join(day);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, format!("{}\n", lines.join("\n"))).unwrap();
        path
    }

    fn token_count(timestamp: &str, primary: &str, secondary: &str) -> String {
        format!(
            r#"{{"timestamp":"{timestamp}","type":"event_msg","payload":{{"type":"token_count","rate_limits":{{"limit_id":"codex","primary":{primary},"secondary":{secondary}}}}}}}"#
        )
    }

    fn window_json(percent: f64, minutes: u64, resets_at: i64) -> String {
        format!(
            r#"{{"used_percent":{percent},"window_minutes":{minutes},"resets_at":{resets_at}}}"#
        )
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("proofstack-usage-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn grok_billing_log(root: &Path, config: serde_json::Value) -> PathBuf {
        let path = root.join("unified.jsonl");
        let event = serde_json::json!({
            "ts": "2026-09-21T12:00:00.000Z",
            "msg": GROK_BILLING_EVENT,
            "ctx": { "config": config },
        });
        fs::write(&path, format!("{event}\n")).unwrap();
        path
    }

    #[test]
    fn status_line_capture_is_disabled_for_windows_until_its_script_is_native() {
        assert_eq!(claude_status_line_supported(), !cfg!(windows));
    }

    #[test]
    fn reads_the_last_reading_in_a_rollout() {
        let root = temp_root("last-reading");
        rollout(
            &root,
            "2026/08/06",
            "rollout-a.jsonl",
            &[
                &token_count(
                    "2026-08-06T10:00:00.000Z",
                    &window_json(41.0, 10080, 100),
                    "null",
                ),
                &token_count(
                    "2026-08-06T23:34:01.082Z",
                    &window_json(93.0, 10080, 200),
                    "null",
                ),
            ],
        );

        let sample = codex_usage(&root).expect("a reading");
        assert_eq!(sample.windows.len(), 1);
        assert_eq!(sample.windows[0].key, "primary");
        assert_eq!(sample.windows[0].percent_used, 93.0);
        assert_eq!(sample.windows[0].resets_at, Some(200));
        assert_eq!(sample.windows[0].window_minutes, Some(10080));
        assert_eq!(
            sample.captured_at.as_deref(),
            Some("2026-08-06T23:34:01.082Z")
        );
    }

    #[test]
    fn null_windows_do_not_mask_a_real_reading_above_them() {
        let root = temp_root("null-windows");
        rollout(
            &root,
            "2026/08/06",
            "rollout-a.jsonl",
            &[
                &token_count(
                    "2026-08-06T10:00:00.000Z",
                    &window_json(77.0, 10080, 300),
                    "null",
                ),
                &token_count("2026-08-06T11:00:00.000Z", "null", "null"),
            ],
        );

        let sample = codex_usage(&root).expect("a reading");
        assert_eq!(sample.windows[0].percent_used, 77.0);
    }

    #[test]
    fn reports_every_window_the_provider_does_in_rank_order() {
        let root = temp_root("both-windows");
        rollout(
            &root,
            "2026/08/06",
            "rollout-a.jsonl",
            &[&token_count(
                "2026-08-06T10:00:00.000Z",
                &window_json(12.0, 300, 400),
                &window_json(88.0, 10080, 900),
            )],
        );

        let sample = codex_usage(&root).expect("a reading");
        assert_eq!(sample.windows.len(), 2);
        assert_eq!(sample.windows[0].key, "primary");
        assert_eq!(sample.windows[0].percent_used, 12.0);
        assert_eq!(sample.windows[0].window_minutes, Some(300));
        assert_eq!(sample.windows[1].key, "secondary");
        assert_eq!(sample.windows[1].percent_used, 88.0);
        assert_eq!(sample.windows[1].window_minutes, Some(10080));
    }

    #[test]
    fn falls_back_to_an_older_rollout_when_the_newest_has_no_quota() {
        let root = temp_root("fallback");
        let older = rollout(
            &root,
            "2026/08/05",
            "rollout-old.jsonl",
            &[&token_count(
                "2026-08-05T10:00:00.000Z",
                &window_json(64.0, 10080, 500),
                "null",
            )],
        );
        let newer = rollout(
            &root,
            "2026/08/06",
            "rollout-new.jsonl",
            &["{\"type\":\"turn\"}"],
        );
        // mtime decides the order, so make the empty one unambiguously newer.
        let now = SystemTime::now();
        filetime_set(&older, now - std::time::Duration::from_secs(600));
        filetime_set(&newer, now);

        let sample = codex_usage(&root).expect("a reading");
        assert_eq!(sample.windows[0].percent_used, 64.0);
    }

    #[test]
    fn a_tail_read_never_returns_the_fragment_it_landed_in_the_middle_of() {
        let root = temp_root("tail");
        let path = rollout(
            &root,
            "2026/08/06",
            "rollout-a.jsonl",
            &["first line", "second line", "third line"],
        );

        // Small enough to land inside "second line", so only whole lines after
        // it survive.
        let tail = read_tail(&path, 18).expect("a tail");
        assert!(!tail.contains("first"));
        assert!(!tail.contains("second"));
        assert!(tail.contains("third line"));

        // A limit past the start of the file is the whole file.
        let whole = read_tail(&path, 4096).expect("the file");
        assert!(whole.contains("first line"));
    }

    #[test]
    fn a_quota_event_is_found_in_a_rollout_far_larger_than_the_tail() {
        let root = temp_root("big");
        let filler = format!(r#"{{"type":"noise","text":"{}"}}"#, "x".repeat(4096));
        let mut lines: Vec<String> = (0..64).map(|_| filler.clone()).collect();
        lines.push(token_count(
            "2026-08-06T12:00:00.000Z",
            &window_json(58.0, 300, 700),
            "null",
        ));
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        rollout(&root, "2026/08/06", "rollout-a.jsonl", &refs);

        let sample = codex_usage(&root).expect("a reading");
        assert_eq!(sample.windows[0].percent_used, 58.0);
    }

    /// The near tail is an optimisation, so it must not become an answer.
    ///
    /// A reading further back than `RECENT_TAIL_BYTES` still has to be found:
    /// a session that has said a great deal since its last quota event is
    /// exactly when someone is looking at the meter.
    #[test]
    fn a_reading_past_the_near_tail_is_still_found_in_the_far_one() {
        let root = temp_root("near-tail");
        let filler = format!(r#"{{"type":"noise","text":"{}"}}"#, "x".repeat(4096));
        let mut lines: Vec<String> = vec![token_count(
            "2026-08-06T12:00:00.000Z",
            &window_json(58.0, 300, 700),
            "null",
        )];
        // Comfortably more than the near tail, comfortably less than the far.
        lines.extend((0..80).map(|_| filler.clone()));
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let path = rollout(&root, "2026/08/06", "rollout-a.jsonl", &refs);

        assert!(
            fs::metadata(&path).unwrap().len() > RECENT_TAIL_BYTES,
            "the fixture no longer outgrows the near tail"
        );
        assert!(rate_limit_in_tail(&path, RECENT_TAIL_BYTES).is_none());
        assert_eq!(
            last_rate_limit(&path).expect("a reading").windows[0].percent_used,
            58.0
        );
    }

    #[test]
    fn a_tree_with_no_rollouts_reads_as_no_data_rather_than_zero() {
        let root = temp_root("empty");
        assert!(codex_usage(&root).is_none());
        assert!(codex_usage(&root.join("missing")).is_none());
    }

    #[test]
    fn providers_without_a_local_source_report_nothing() {
        assert!(provider_usage(crate::agents::AGENT_KIMI_CLI).is_none());
        assert!(provider_usage("nonsense").is_none());
        // And nothing to watch either, so the watcher never wakes the bar for
        // a provider whose meter is a dash by definition.
        assert!(source_stamp(crate::agents::AGENT_KIMI_CLI).is_none());
        assert!(source_stamp("nonsense").is_none());
        assert!(!WATCHED_PROVIDERS.contains(&crate::agents::AGENT_KIMI_CLI));
    }

    #[test]
    fn reads_groks_weekly_account_allowance_from_its_billing_event() {
        let root = temp_root("grok-billing");
        let path = grok_billing_log(
            &root,
            serde_json::json!({
                "creditUsagePercent": 52.0,
                "billingPeriodStart": "2026-09-19T19:05:59.115902+00:00",
                "billingPeriodEnd": "2026-09-26T19:05:59.115902+00:00",
            }),
        );

        let sample = grok_usage(&path).expect("a Grok reading");
        assert_eq!(sample.windows.len(), 1);
        assert_eq!(sample.windows[0].key, "seven_day");
        assert_eq!(sample.windows[0].percent_used, 52.0);
        assert_eq!(sample.windows[0].window_minutes, Some(10_080));
        assert_eq!(
            sample.windows[0].resets_at,
            Some(
                crate::token_activity::parse_rfc3339("2026-09-26T19:05:59.115902+00:00").unwrap()
                    / 1_000
            )
        );
        assert_eq!(
            sample.captured_at.as_deref(),
            Some("2026-09-21T12:00:00.000Z")
        );
    }

    #[test]
    fn an_incomplete_grok_billing_event_is_not_a_zero_percent_reading() {
        let root = temp_root("grok-no-billing");
        let path = grok_billing_log(&root, serde_json::json!({ "onDemandUsed": { "val": 0 } }));

        assert!(grok_usage(&path).is_none());
    }

    /// The whole watcher rests on this: a rewrite has to look different.
    ///
    /// If it did not, the bar would sit on a stale number for as long as the
    /// backstop poll takes — which is the bug this exists to prevent.
    #[test]
    fn a_source_that_has_been_written_to_stamps_differently() {
        let root = temp_root("stamp");
        let path = root.join("claude-status.json");

        // Nothing written yet is a stable answer, not a change: a watcher that
        // read this as movement would push a reading every tick.
        assert!(stamp_of(&path).is_none());
        assert_eq!(stamp_of(&path), stamp_of(&path));

        fs::write(&path, b"{}").unwrap();
        let first = stamp_of(&path).expect("a stamp");
        assert_eq!(stamp_of(&path), Some(first), "an untouched file moved");

        // A longer payload, because two writes inside one filesystem timestamp
        // tick are told apart by length alone.
        fs::write(&path, br#"{"payload":{}}"#).unwrap();
        assert_ne!(
            stamp_of(&path),
            Some(first),
            "a rewritten file read as stale"
        );
    }

    /* --- the Claude Code capture --- */

    #[test]
    fn switching_codex_profiles_reads_the_selected_home_without_falling_back() {
        let root = temp_root("codex-profile-switch");
        let default = root.join(".codex");
        let work = root.join("accounts/acc_work");
        let personal = root.join("accounts/acc_personal");
        for (home, percent) in [(&default, 90.0), (&work, 12.0), (&personal, 34.0)] {
            let line = token_count(
                "2026-10-04T12:00:00Z",
                &window_json(percent, 300, 100),
                "null",
            );
            rollout(
                &home.join("sessions"),
                "2026/10/04",
                "rollout-test.jsonl",
                &[&line],
            );
        }
        for (selected, expected) in [
            (None, 90.0),
            (Some(work.clone()), 12.0),
            (Some(personal.clone()), 34.0),
        ] {
            let sessions = codex_sessions_dir_in(selected, Some(default.clone())).unwrap();
            assert_eq!(
                codex_usage(&sessions).unwrap().windows[0].percent_used,
                expected
            );
        }
        let sessions =
            codex_sessions_dir_in(Some(root.join("accounts/acc_unused")), Some(default)).unwrap();
        assert!(codex_usage(&sessions).is_none());
    }

    #[test]
    fn switching_claude_profiles_reads_only_that_profiles_capture() {
        let root = temp_root("claude-profile-switch");
        let default = root.join("usage");
        let work = root.join("accounts/acc_work");
        let personal = root.join("accounts/acc_personal");
        let payload = |percent| {
            serde_json::json!({
                "payload": { "rate_limits": { "five_hour": { "used_percentage": percent } } }
            })
        };
        captured(&default, payload(90.0));
        captured(&work.join("usage"), payload(12.0));
        captured(&personal.join("usage"), payload(34.0));

        for (home, expected) in [
            (None, 90.0),
            (Some(work.as_path()), 12.0),
            (Some(personal.as_path()), 34.0),
        ] {
            let path = captured_status_path(&claude_capture_root_in(&default, home));
            assert_eq!(
                claude_usage(&path).unwrap().windows[0].percent_used,
                expected
            );
        }
        let unused = root.join("accounts/acc_unused");
        let path = captured_status_path(&claude_capture_root_in(&default, Some(&unused)));
        assert!(
            claude_usage(&path).is_none(),
            "an unused profile must not borrow another account's quota"
        );
    }

    fn captured(root: &Path, body: serde_json::Value) -> PathBuf {
        fs::create_dir_all(root).unwrap();
        let path = captured_status_path(root);
        fs::write(&path, body.to_string()).unwrap();
        path
    }

    #[test]
    fn a_captured_payload_keeps_every_window_in_reading_order() {
        let root = temp_root("claude-capture");
        // A model-scoped weekly beside the two plain windows — the shape a Max
        // plan reports. Its name is not on any whitelist here, deliberately.
        let path = captured(
            &root,
            serde_json::json!({
                "capturedAt": "2026-08-06T23:34:01Z",
                "payload": { "rate_limits": {
                    "seven_day_fable": { "used_percentage": 14.0, "resets_at": 200 },
                    "five_hour": { "used_percentage": 7.4, "resets_at": 100 },
                    "seven_day": { "used_percentage": 27.6, "resets_at": 200 },
                }},
            }),
        );

        let sample = claude_usage(&path).expect("a reading");
        let keys: Vec<&str> = sample
            .windows
            .iter()
            .map(|window| window.key.as_str())
            .collect();
        assert_eq!(keys, vec!["five_hour", "seven_day", "seven_day_fable"]);
        assert_eq!(sample.windows[0].percent_used, 7.4);
        assert_eq!(sample.windows[0].resets_at, Some(100));
        assert_eq!(sample.windows[0].window_minutes, Some(300));
        assert_eq!(sample.windows[1].percent_used, 27.6);
        assert_eq!(sample.windows[1].window_minutes, Some(10_080));
        assert_eq!(sample.windows[2].percent_used, 14.0);
        assert_eq!(sample.windows[2].window_minutes, Some(10_080));
        assert_eq!(sample.captured_at.as_deref(), Some("2026-08-06T23:34:01Z"));
    }

    #[test]
    fn a_payload_with_only_the_five_hour_window_still_reads() {
        let root = temp_root("claude-five-hour");
        let path = captured(
            &root,
            serde_json::json!({
                "capturedAt": "2026-08-06T23:34:01Z",
                "payload": { "rate_limits": {
                    "five_hour": { "used_percentage": 7.4, "resets_at": 100 },
                }},
            }),
        );

        let sample = claude_usage(&path).expect("a reading");
        assert_eq!(sample.windows.len(), 1);
        assert_eq!(sample.windows[0].percent_used, 7.4);
        assert_eq!(sample.windows[0].window_minutes, Some(300));
    }

    #[test]
    fn a_payload_with_no_quota_block_reads_as_no_data_rather_than_zero() {
        let root = temp_root("claude-no-quota");
        // Claude Code omits `rate_limits` entirely on an API-key account, and
        // "0% used" would be a flat lie about an account with no limit at all.
        let path = captured(
            &root,
            serde_json::json!({ "capturedAt": "2026-08-06T23:34:01Z", "payload": { "cwd": "/x" } }),
        );
        assert!(claude_usage(&path).is_none());
        assert!(claude_usage(&root.join("never-written.json")).is_none());
    }

    #[test]
    fn installing_the_status_line_leaves_a_runnable_script_and_matching_settings() {
        let root = temp_root("claude-install").join("usage");
        let settings = install_status_line(&root).expect("the settings file");

        let script = root.join(STATUS_LINE_SCRIPT);
        assert!(script.is_file());

        // The settings must name the script exactly, quoted, because every
        // macOS install path contains a space.
        let body: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            body.pointer("/statusLine/command")
                .unwrap()
                .as_str()
                .unwrap(),
            format!("'{}'", script.display())
        );
        assert_eq!(body.pointer("/statusLine/type").unwrap(), "command");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&script).unwrap().permissions().mode() & 0o777,
                0o700,
                "the script is readable by other users"
            );
        }
    }

    /// The generated script, run for real against a fake payload.
    ///
    /// The parts that can only break in a shell — `$0` resolving to a folder
    /// with a space in it, the delegate still getting its stdin — are the parts
    /// no amount of Rust testing reaches.
    #[test]
    #[cfg(unix)]
    fn the_status_line_captures_the_payload_and_still_runs_the_one_it_replaced() {
        use std::process::{Command, Stdio};

        // A space in the path, because "Application Support" always has one.
        let root = temp_root("claude script").join("usage");
        install_status_line(&root).expect("the settings file");

        // Stand in for whatever the user already had configured.
        let marker = root.join("delegate-ran");
        write_private(
            &root.join(STATUS_LINE_DELEGATE),
            format!(
                "cat >{}\nprintf 'my status line'\n",
                shell_quote(marker.to_str().unwrap())
            )
            .as_bytes(),
            0o700,
        )
        .unwrap();

        let payload = serde_json::json!({
            "cwd": "/x",
            "rate_limits": { "seven_day": { "used_percentage": 41.0, "resets_at": 900 } },
        })
        .to_string();

        let mut child = Command::new(root.join(STATUS_LINE_SCRIPT))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the script is runnable");
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), payload.as_bytes()).unwrap();
        let output = child.wait_with_output().unwrap();

        assert!(output.status.success(), "the status line reported failure");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "my status line",
            "the pane lost the status line it already had"
        );
        assert_eq!(
            fs::read_to_string(&marker).unwrap(),
            payload,
            "the delegate was run without the payload it expects on stdin"
        );

        let sample = claude_usage(&captured_status_path(&root)).expect("a reading");
        assert_eq!(sample.windows[0].percent_used, 41.0);
        assert_eq!(sample.windows[0].resets_at, Some(900));
        assert!(
            sample.captured_at.is_some(),
            "a reading with no capture time would pass for live"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_status_line_that_fails_does_not_cost_the_reading() {
        use std::process::{Command, Stdio};

        let root = temp_root("claude-bad-delegate").join("usage");
        install_status_line(&root).expect("the settings file");
        write_private(&root.join(STATUS_LINE_DELEGATE), b"exit 3\n", 0o700).unwrap();

        let payload =
            serde_json::json!({ "rate_limits": { "five_hour": { "used_percentage": 12.0 } } })
                .to_string();
        let mut child = Command::new(root.join(STATUS_LINE_SCRIPT))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), payload.as_bytes()).unwrap();

        // Capture happens before delegation, and the script always exits clean,
        // so a broken status line costs the pane nothing and the meter nothing.
        assert!(child.wait().unwrap().success());
        assert_eq!(
            claude_usage(&captured_status_path(&root)).unwrap().windows[0].percent_used,
            12.0
        );
    }

    #[test]
    fn a_path_with_a_quote_in_it_is_still_one_shell_word() {
        assert_eq!(shell_quote("/tmp/plain"), "'/tmp/plain'");
        assert_eq!(
            shell_quote("/Users/a/Application Support/x"),
            "'/Users/a/Application Support/x'"
        );
        // The case that would otherwise end the quoted word early and leave the
        // rest of the path being read as arguments.
        assert_eq!(shell_quote("/tmp/it's"), r#"'/tmp/it'\''s'"#);
    }

    #[test]
    fn the_flag_names_the_settings_file_the_script_was_installed_beside() {
        let root = temp_root("claude-flag").join("usage");
        let args = launch_args_in(&root).expect("the flag");
        assert_eq!(
            args,
            vec![
                "--settings".to_string(),
                root.join(STATUS_LINE_SETTINGS)
                    .to_string_lossy()
                    .to_string(),
            ]
        );
    }

    /// The loop guard has to compare paths, not file names.
    ///
    /// This user's own status line was `~/.orca/agent-hooks/claude-statusline.sh`
    /// — the same file name this module generates. A `contains(file_name)` guard
    /// matched it, decided it was FlagForge AI's own script, and quietly dropped
    /// the status line it was supposed to preserve.
    #[test]
    fn a_status_line_that_merely_shares_our_file_name_is_still_delegated_to() {
        let root = temp_root("claude-samename");
        let ours = root.join("usage").join(STATUS_LINE_SCRIPT);
        let settings = root.join("settings.json");

        // Their script. Same file name, different path — the case that broke.
        let theirs = format!("/Users/someone/.orca/agent-hooks/{STATUS_LINE_SCRIPT}");
        fs::write(
            &settings,
            serde_json::json!({ "statusLine": { "command": theirs } }).to_string(),
        )
        .unwrap();
        assert_eq!(status_line_in(&settings, &ours).as_deref(), Some(&*theirs));

        // Ours, quoted the way `install_status_line` writes it. Delegating to
        // this would have the script invoke itself for as long as it survived.
        fs::write(
            &settings,
            serde_json::json!({
                "statusLine": { "command": shell_quote(ours.to_str().unwrap()) }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(status_line_in(&settings, &ours), None);

        // No status line at all, and no settings file at all.
        fs::write(&settings, "{}").unwrap();
        assert_eq!(status_line_in(&settings, &ours), None);
        assert_eq!(status_line_in(&root.join("absent.json"), &ours), None);
    }

    #[test]
    fn a_folder_that_cannot_be_written_costs_the_meter_and_not_the_launch() {
        // A file where the capture folder should be: `create_dir_all` fails, so
        // there is no flag — and a pane that opens without its usage meter is
        // the only acceptable way for this to go wrong.
        let root = temp_root("claude-unwritable");
        let blocked = root.join("usage");
        fs::write(&blocked, b"not a directory").unwrap();
        assert!(launch_args_in(&blocked).is_none());
    }

    /// Sets mtime without pulling in a crate for it.
    fn filetime_set(path: &Path, when: SystemTime) {
        let times = std::fs::FileTimes::new()
            .set_accessed(when)
            .set_modified(when);
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(times)
            .unwrap();
    }
}
