//! Live, per-session activity for interactive terminal panes.
//!
//! Sessions in the same canonical folder share a watcher for their lifetime.
//! The session's existing pane/project/workspace ids travel with every
//! snapshot. When two live sessions overlap the same folder, file attribution
//! is intentionally withheld: the filesystem tells us that a path changed,
//! but not which process caused it.

use crate::git;
use crate::session::{RuntimeSessionRecord, RuntimeSessionStatus, SessionTransport};
use crate::store::now_millis;
use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use tauri::{AppHandle, Emitter, Runtime};

pub const EVENT_ACTIVITY: &str = "terminal-activity-changed";

const FILE_EVENT_COALESCE_MS: u64 = 900;
const FILE_EVENT_EMIT_MS: u64 = 250;
const GIT_DEBOUNCE_MS: u64 = 750;
// Process-table refreshes are much more expensive than reading the activity
// snapshot they update. PTY output still catches short-lived commands, while
// this pass only reconciles a process-tree command that changed between those
// events. Lifecycle wakes are coalesced behind the same deadline so a burst of
// status changes cannot repeatedly scan the whole process table.
const COMMAND_POLL_MS: u64 = 5_000;
const MAX_ACTIVITY_FILES: usize = 100;
const MAX_ACTIVITY_SESSIONS: usize = 128;
const MAX_COMMAND_LENGTH: usize = 240;
const MAX_COMMAND_CARRY: usize = 2 * 1024;
const MAX_FILE_PREVIEW_BYTES: usize = 32 * 1024;
const MAX_TASK_SUMMARY_CHARS: usize = 120;
const RECENT_FILE_TASK_MS: u64 = 12_000;

const IGNORED_DIRECTORY_NAMES: [&str; 14] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    ".next",
    ".cache",
    ".proofstack",
    ".proofstack-tmp",
    ".proofstack-data",
    "proofstack-temp",
    "agent-runtime",
    ".turbo",
    ".parcel-cache",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ActivityOperation {
    Edit,
    Create,
    Delete,
    Rename,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivityFile {
    pub path: String,
    pub previous_path: Option<String>,
    pub operation: ActivityOperation,
    pub timestamp: u64,
}

pub use crate::git::GitActivitySummary;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ActivityStatus {
    Starting,
    Working,
    Stopping,
    Stopped,
    Completed,
    Failed,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ActivityAttribution {
    Reliable,
    Ambiguous,
    Unavailable,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ActivityCommandStatus {
    Running,
    LastObserved,
}

/// The complete renderer snapshot for one terminal session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TerminalActivitySnapshot {
    pub terminal_id: String,
    pub session_id: String,
    pub project_id: String,
    pub workspace_configuration_id: Option<String>,
    pub agent_id: Option<String>,
    pub workspace_path: Option<String>,
    pub current_task: Option<String>,
    pub current_command: Option<String>,
    pub current_command_status: Option<ActivityCommandStatus>,
    pub active_file: Option<String>,
    pub files: Vec<ActivityFile>,
    pub git: Option<GitActivitySummary>,
    pub status: ActivityStatus,
    pub attribution: ActivityAttribution,
    pub attribution_notice: Option<String>,
    pub updated_at: u64,
    /// Monotonic within one session. It closes the initial-snapshot/live-event
    /// race in the renderer without comparing wall-clock timestamps.
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TerminalActivityFilePreview {
    pub path: String,
    pub content: String,
    pub truncated: bool,
}

trait ActivityEmitter: Send + Sync {
    fn emit(&self, snapshot: TerminalActivitySnapshot);
}

struct TauriActivityEmitter<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> ActivityEmitter for TauriActivityEmitter<R> {
    fn emit(&self, snapshot: TerminalActivitySnapshot) {
        let _ = self.app.emit(EVENT_ACTIVITY, snapshot);
    }
}

#[derive(Debug, Clone)]
struct NormalizedFileEvent {
    path: PathBuf,
    previous_path: Option<PathBuf>,
    operation: ActivityOperation,
    rename_mode: Option<RenameMode>,
}

struct ActivitySession {
    canonical_root: PathBuf,
    process_id: Option<u32>,
    // Watcher lifecycle operations can wait for a callback. That callback
    // reads `sessions`, so never lock or drop this watcher under that table.
    watcher: Option<Arc<Mutex<RecommendedWatcher>>>,
    watcher_available: bool,
    emitter: Arc<dyn ActivityEmitter>,
    snapshot: TerminalActivitySnapshot,
    files: HashMap<String, ActivityFile>,
    last_emitted: HashMap<String, (ActivityOperation, u64)>,
    pending_rename: Option<(PathBuf, u64)>,
    last_rename: Option<(PathBuf, PathBuf, u64)>,
    command_carry: String,
    /// A user-entered header line wins over automatic activity until it is
    /// cleared. It is session-local by design: a restarted terminal gets a
    /// fresh description of its new process rather than inheriting stale work.
    manual_task: Option<String>,
}

struct GitCheckRequest {
    root: PathBuf,
    due_at: u64,
}

/// Application-owned activity state. One instance is registered in Tauri
/// managed state and outlives individual invoke calls and React mounts.
pub struct ActivityManager {
    sessions: Mutex<HashMap<String, ActivitySession>>,
    // Serialize watch creation without holding the table callbacks read.
    watch_start: Mutex<()>,
    window_focused: AtomicBool,
    git_checks: Sender<GitCheckRequest>,
    command_wake: Sender<()>,
    watch_adds: Sender<(String, PathBuf)>,
    output_observations: SyncSender<(String, String)>,
}

impl ActivityManager {
    pub fn new() -> Arc<Self> {
        let (git_checks, receiver) = mpsc::channel();
        let (command_wake, command_receiver) = mpsc::channel();
        let (watch_adds, watch_receiver) = mpsc::channel();
        let (output_observations, output_receiver) = mpsc::sync_channel(256);
        let manager = Arc::new(Self {
            sessions: Mutex::new(HashMap::new()),
            watch_start: Mutex::new(()),
            // Until Tauri reports otherwise, assume startup is foregrounded.
            window_focused: AtomicBool::new(true),
            git_checks,
            command_wake,
            watch_adds,
            output_observations,
        });

        let output_manager = Arc::downgrade(&manager);
        let _ = thread::Builder::new()
            .name("proofstack-output-activity".to_string())
            .spawn(move || {
                while let Ok((session_id, data)) = output_receiver.recv() {
                    let Some(manager) = output_manager.upgrade() else {
                        return;
                    };
                    manager.observe_output(&session_id, &data);
                }
            });
        let weak = Arc::downgrade(&manager);
        let _ = thread::Builder::new()
            .name("proofstack-git-activity".to_string())
            .spawn(move || git_worker(weak, receiver));
        let weak = Arc::downgrade(&manager);
        let _ = thread::Builder::new()
            .name("proofstack-command-activity".to_string())
            .spawn(move || command_worker(weak, command_receiver));
        let weak = Arc::downgrade(&manager);
        let _ = thread::Builder::new()
            .name("proofstack-activity-watch".to_string())
            .spawn(move || extra_watch_worker(weak, watch_receiver));
        manager
    }

    /// Process-tree scans are only useful while the terminal UI is visible.
    /// Wake the worker on both transitions so it can stop promptly in the
    /// background and refresh once as soon as the window returns.
    pub fn set_window_focused(&self, focused: bool) {
        let changed = self.window_focused.swap(focused, Ordering::Relaxed) != focused;
        if changed {
            self.wake_command_worker();
        }
    }

    fn window_focused(&self) -> bool {
        self.window_focused.load(Ordering::Relaxed)
    }

    /// Starts watching the exact working directory the existing session record
    /// received. Pipe-backed native chat sessions and workspace-less sessions
    /// have no terminal filesystem surface and are skipped.
    pub fn start<R: Runtime>(
        self: &Arc<Self>,
        app: AppHandle<R>,
        record: &RuntimeSessionRecord,
        process_id: Option<u32>,
    ) {
        if record.transport != SessionTransport::Pty {
            return;
        }
        let Some(configured_root) = record.working_directory.as_ref() else {
            return;
        };

        let emitter: Arc<dyn ActivityEmitter> = Arc::new(TauriActivityEmitter { app });
        self.start_with_process(record, emitter, PathBuf::from(configured_root), process_id);
    }

    #[cfg(test)]
    fn start_with_emitter(
        self: &Arc<Self>,
        record: &RuntimeSessionRecord,
        emitter: Arc<dyn ActivityEmitter>,
        configured_root: PathBuf,
    ) {
        self.start_with_process(record, emitter, configured_root, None);
    }

    fn start_with_process(
        self: &Arc<Self>,
        record: &RuntimeSessionRecord,
        emitter: Arc<dyn ActivityEmitter>,
        configured_root: PathBuf,
        process_id: Option<u32>,
    ) {
        let watch_start = self
            .watch_start
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let canonical_root = fs::canonicalize(&configured_root).unwrap_or(configured_root);
        let (registered, shared_watcher) = {
            let Ok(sessions) = self.sessions.lock() else {
                return;
            };
            let registered = sessions.contains_key(&record.id);
            let watcher = if let Some(session) = sessions.get(&record.id) {
                session.watcher.clone()
            } else {
                sessions.values().find_map(|session| {
                    (session.canonical_root == canonical_root)
                        .then(|| session.watcher.clone())
                        .flatten()
                })
            };
            (registered, watcher)
        };
        // Status registration must not rebuild a watcher. Many agents sharing
        // a folder also must not each subscribe to the same native event stream.
        let watcher = shared_watcher.or_else(|| {
            (!registered && canonical_root.is_dir())
                .then(|| make_watcher(self, &canonical_root))
                .flatten()
                .map(|watcher| Arc::new(Mutex::new(watcher)))
        });
        let watcher_available = watcher.is_some();
        let now = now_millis();
        let terminal_id = record
            .terminal_configuration_id
            .clone()
            .unwrap_or_else(|| format!("session:{}", record.id));
        let snapshot = TerminalActivitySnapshot {
            terminal_id,
            session_id: record.id.clone(),
            project_id: record.project_id.clone(),
            workspace_configuration_id: record.workspace_configuration_id.clone(),
            agent_id: Some(record.runtime_id.clone()),
            workspace_path: Some(canonical_root.to_string_lossy().into_owned()),
            current_task: None,
            current_command: None,
            current_command_status: None,
            active_file: None,
            files: Vec::new(),
            git: None,
            status: status_for(record.status),
            attribution: if watcher_available {
                ActivityAttribution::Reliable
            } else {
                ActivityAttribution::Unavailable
            },
            attribution_notice: if watcher_available {
                None
            } else {
                Some("Filesystem watching is unavailable for this working folder.".to_string())
            },
            updated_at: now,
            revision: 1,
        };
        let activity = ActivitySession {
            canonical_root: canonical_root.clone(),
            process_id,
            watcher,
            watcher_available,
            emitter,
            snapshot,
            files: HashMap::new(),
            last_emitted: HashMap::new(),
            pending_rename: None,
            last_rename: None,
            command_carry: String::new(),
            manual_task: None,
        };

        let pending = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            if sessions.contains_key(&record.id) {
                let Some(session) = sessions.get_mut(&record.id) else {
                    return;
                };
                let mut changed = false;
                if process_id.is_some() && session.process_id != process_id {
                    session.process_id = process_id;
                    changed = true;
                }
                let next_status = status_for(record.status);
                if session.snapshot.status != next_status {
                    session.snapshot.status = next_status;
                    changed = true;
                }
                if changed {
                    touch_snapshot(&mut session.snapshot);
                    vec![emission_for(session)]
                } else {
                    Vec::new()
                }
            } else {
                sessions.insert(record.id.clone(), activity);
                prune_finished_sessions(&mut sessions);
                let mut pending = self.refresh_attribution_locked(&mut sessions);
                if !pending
                    .iter()
                    .any(|emission| emission.snapshot.session_id == record.id)
                {
                    if let Some(session) = sessions.get(&record.id) {
                        pending.push(emission_for(session));
                    }
                }
                pending
            }
        };
        drop(watch_start);
        emit_all(pending);
        self.schedule_git(canonical_root);
        self.wake_command_worker();
    }

    pub fn update_status(&self, session_id: &str, status: RuntimeSessionStatus) {
        let pending = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get_mut(session_id) else {
                return;
            };
            let next = status_for(status);
            let command_finished = is_terminal_runtime_status(status)
                && session.snapshot.current_command_status == Some(ActivityCommandStatus::Running);
            if session.snapshot.status == next && !command_finished {
                None
            } else {
                session.snapshot.status = next;
                if command_finished {
                    session.snapshot.current_command_status =
                        Some(ActivityCommandStatus::LastObserved);
                }
                refresh_current_task(session, now_millis());
                touch_snapshot(&mut session.snapshot);
                Some(emission_for(session))
            }
        };
        if let Some(pending) = pending {
            pending.emitter.emit(pending.snapshot);
        }
        self.wake_command_worker();
    }

    /// Stops the watcher but retains the final activity snapshot for the same
    /// finished terminal surface. A later session gets a new session id and a
    /// clean activity list.
    pub fn stop(&self, session_id: &str, status: RuntimeSessionStatus) {
        let (pending, watcher) = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get_mut(session_id) else {
                return;
            };
            let watcher = session.watcher.take();
            session.snapshot.status = status_for(status);
            if is_terminal_runtime_status(status)
                && session.snapshot.current_command_status == Some(ActivityCommandStatus::Running)
            {
                session.snapshot.current_command_status = Some(ActivityCommandStatus::LastObserved);
            }
            refresh_current_task(session, now_millis());
            touch_snapshot(&mut session.snapshot);
            let mut pending = self.refresh_attribution_locked(&mut sessions);
            if !pending
                .iter()
                .any(|emission| emission.snapshot.session_id == session_id)
            {
                if let Some(session) = sessions.get(session_id) {
                    pending.push(emission_for(session));
                }
            }
            (pending, watcher)
        };
        drop(watcher);
        emit_all(pending);
        self.wake_command_worker();
    }

    pub fn snapshot(&self, session_id: &str) -> Option<TerminalActivitySnapshot> {
        self.sessions
            .lock()
            .ok()?
            .get(session_id)
            .map(|session| session.snapshot.clone())
    }

    /// Existence only. The PTY reader used to clone the full snapshot on every
    /// output chunk just to decide whether to start watching, which is how a
    /// keystroke became a Vec-of-files copy on the hottest path in the app.
    pub fn has_session(&self, session_id: &str) -> bool {
        self.sessions
            .lock()
            .ok()
            .is_some_and(|sessions| sessions.contains_key(session_id))
    }

    /// Sets the one-line description shown in a terminal header. `None` clears
    /// the user's override and immediately returns the pane to live automatic
    /// activity derived from this exact session's files and commands.
    pub fn set_manual_task(
        &self,
        session_id: &str,
        summary: Option<&str>,
    ) -> Result<TerminalActivitySnapshot, String> {
        let summary = normalize_task_summary(summary.unwrap_or_default())?;
        let pending = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| "Terminal activity is unavailable right now.".to_string())?;
            let session = sessions
                .get_mut(session_id)
                .ok_or_else(|| "That terminal session is no longer available.".to_string())?;
            session.manual_task = summary;
            let changed = refresh_current_task(session, now_millis());
            if changed {
                touch_snapshot(&mut session.snapshot);
                Some(emission_for(session))
            } else {
                None
            }
        };
        if let Some(pending) = pending {
            pending.emitter.emit(pending.snapshot);
        }
        self.snapshot(session_id)
            .ok_or_else(|| "That terminal session is no longer available.".to_string())
    }

    /// Reads a bounded preview only for a file this exact session already
    /// reported. The path is revalidated after canonicalization so a symlink
    /// cannot turn the activity card into an arbitrary file reader.
    pub fn file_preview(
        &self,
        session_id: &str,
        relative_path: &str,
    ) -> Option<TerminalActivityFilePreview> {
        let (root, known_path) = {
            let sessions = self.sessions.lock().ok()?;
            let session = sessions.get(session_id)?;
            (
                session.canonical_root.clone(),
                session
                    .snapshot
                    .files
                    .iter()
                    .any(|file| file.path == relative_path),
            )
        };
        if !known_path {
            return None;
        }

        let requested = Path::new(relative_path);
        if requested.is_absolute() {
            return None;
        }
        let candidate = root.join(requested);
        if !allowed_path(&root, &candidate) {
            return None;
        }
        let resolved = fs::canonicalize(candidate).ok()?;
        if !resolved.starts_with(&root) || !allowed_path(&root, &resolved) {
            return None;
        }
        let metadata = fs::metadata(&resolved).ok()?;
        if metadata.is_dir() {
            return None;
        }

        let mut bytes = Vec::new();
        fs::File::open(&resolved)
            .ok()?
            .take((MAX_FILE_PREVIEW_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .ok()?;
        let truncated = bytes.len() > MAX_FILE_PREVIEW_BYTES;
        let mut content = String::from_utf8_lossy(&bytes).into_owned();
        if truncated {
            let mut end = MAX_FILE_PREVIEW_BYTES.min(content.len());
            while end > 0 && !content.is_char_boundary(end) {
                end -= 1;
            }
            content.truncate(end);
        }

        Some(TerminalActivityFilePreview {
            path: relative_path.to_string(),
            content,
            truncated,
        })
    }

    fn schedule_git(&self, root: PathBuf) {
        let _ = self.git_checks.send(GitCheckRequest {
            root,
            due_at: now_millis().saturating_add(GIT_DEBOUNCE_MS),
        });
    }

    fn wake_command_worker(&self) {
        let _ = self.command_wake.send(());
    }

    fn has_live_process_sessions(&self) -> bool {
        self.sessions.lock().ok().is_some_and(|sessions| {
            sessions.values().any(|session| {
                is_live_activity_status(session.snapshot.status) && session.process_id.is_some()
            })
        })
    }

    /// Activity is best-effort metadata. Its locks, filesystem probes and
    /// event handlers must never backpressure the session's PTY output pump.
    pub fn enqueue_output(&self, session_id: &str, data: &str) {
        // Each session event is capped at 8 KiB. This queue is bounded, and a
        // saturated metadata worker may skip observations without losing any
        // terminal bytes, replay, or Swarm message capture.
        let _ = self
            .output_observations
            .try_send((session_id.to_string(), data.to_string()));
    }

    /// Parses command markers from the PTY stream for this exact session.
    ///
    /// A coding CLI often runs short-lived commands too quickly for a process
    /// table poll to catch them. This is only a best-effort supplement to the
    /// process-tree probe below: the bytes are already being delivered to this
    /// session's terminal, and the parser never turns a line from another
    /// session into activity here.
    pub fn observe_output(&self, session_id: &str, data: &str) {
        let pending = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get_mut(session_id) else {
                return;
            };

            if data.contains('\u{1b}') {
                let cleaned = strip_terminal_sequences(data);
                if !cleaned.is_empty() {
                    session.command_carry.push_str(&cleaned);
                }
            } else if data.contains('\r') {
                session.command_carry.extend(data.chars().map(|character| {
                    if character == '\r' {
                        '\n'
                    } else {
                        character
                    }
                }));
            } else if !data.is_empty() {
                session.command_carry.push_str(data);
            }
            trim_command_carry(&mut session.command_carry);

            let mut detected = None;
            while let Some(newline) = session.command_carry.find('\n') {
                let line = session.command_carry[..newline].to_string();
                session.command_carry.drain(..=newline);
                if let Some(command) = parse_output_command(&line) {
                    detected = Some(command);
                }
            }
            let Some((command, _)) = detected else {
                return;
            };
            let command = crate::credentials::redact(&command);
            // Printed text is historical evidence, not proof of a live process.
            // Do not let replayed output replace a process-confirmed command.
            if !is_live_activity_status(session.snapshot.status)
                || session.snapshot.current_command_status == Some(ActivityCommandStatus::Running)
            {
                return;
            }
            let status = ActivityCommandStatus::LastObserved;
            if session.snapshot.current_command.as_deref() == Some(command.as_str())
                && session.snapshot.current_command_status == Some(status)
            {
                return;
            }
            session.snapshot.current_command = Some(command);
            session.snapshot.current_command_status = Some(status);
            refresh_current_task(session, now_millis());
            touch_snapshot(&mut session.snapshot);
            Some(emission_for(session))
        };
        if let Some(pending) = pending {
            pending.emitter.emit(pending.snapshot);
        }
    }

    fn refresh_commands(&self, system: &mut System) {
        let roots = {
            let Ok(sessions) = self.sessions.lock() else {
                return;
            };
            sessions
                .values()
                .filter(|session| is_live_activity_status(session.snapshot.status))
                .filter_map(|session| {
                    session
                        .process_id
                        .map(|process_id| (session.snapshot.session_id.clone(), process_id))
                })
                .collect::<Vec<_>>()
        };
        if roots.is_empty() {
            let pending = {
                let Ok(mut sessions) = self.sessions.lock() else {
                    return;
                };
                sessions
                    .values_mut()
                    .filter_map(|session| {
                        if refresh_current_task(session, now_millis()) {
                            touch_snapshot(&mut session.snapshot);
                            Some(emission_for(session))
                        } else {
                            None
                        }
                    })
                    .collect()
            };
            emit_all(pending);
            return;
        }

        // Parent pointers are cheap; argv is not. Enumerate the table once
        // without command lines, then refresh argv only for the session trees
        // we will actually display. Repeating this process scan every five
        // seconds keeps command state useful without pinning a core at idle.
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::new());
        let tree_pids: Vec<Pid> = roots
            .iter()
            .flat_map(|(_, process_id)| process_tree_pids(system, Pid::from_u32(*process_id)))
            .collect();
        if !tree_pids.is_empty() {
            system.refresh_processes_specifics(
                ProcessesToUpdate::Some(tree_pids.as_slice()),
                false,
                ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
            );
        }
        let commands = roots
            .iter()
            .map(|(session_id, process_id)| {
                (
                    session_id.clone(),
                    command_for_process_tree(system, Pid::from_u32(*process_id)),
                )
            })
            .collect::<Vec<_>>();

        let pending = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let mut pending = Vec::new();
            for (session_id, command) in commands {
                let Some(session) = sessions.get_mut(&session_id) else {
                    continue;
                };
                // A process scan runs outside the lock; the session may have
                // finished while it was in flight.
                if !is_live_activity_status(session.snapshot.status) {
                    continue;
                }
                let (next_command, next_status) = match command {
                    Some(command) => (
                        Some(crate::credentials::redact(&command)),
                        Some(ActivityCommandStatus::Running),
                    ),
                    None if session.snapshot.current_command.is_some()
                        && session.snapshot.current_command_status
                            == Some(ActivityCommandStatus::Running) =>
                    {
                        (
                            session.snapshot.current_command.clone(),
                            Some(ActivityCommandStatus::LastObserved),
                        )
                    }
                    None => (
                        session.snapshot.current_command.clone(),
                        session.snapshot.current_command_status,
                    ),
                };
                let command_changed = session.snapshot.current_command != next_command
                    || session.snapshot.current_command_status != next_status;
                if command_changed {
                    session.snapshot.current_command = next_command;
                    session.snapshot.current_command_status = next_status;
                }
                let task_changed = refresh_current_task(session, now_millis());
                if command_changed || task_changed {
                    touch_snapshot(&mut session.snapshot);
                    pending.push(emission_for(session));
                }
            }
            pending
        };
        emit_all(pending);
    }

    fn handle_root_notify(&self, root: &Path, result: notify::Result<Event>) {
        // Pick a current subscriber, so stopping the session that first opened
        // this watch cannot orphan the remaining sessions' activity. The normal
        // attribution check still withholds events with multiple possible owners.
        let session_id = self.sessions.lock().ok().and_then(|sessions| {
            sessions.iter().find_map(|(id, session)| {
                (session.canonical_root == root && session.watcher.is_some()).then(|| id.clone())
            })
        });
        if let Some(session_id) = session_id {
            self.handle_notify(&session_id, result);
        }
    }

    fn handle_notify(&self, session_id: &str, result: notify::Result<Event>) {
        let Ok(event) = result else {
            return;
        };
        self.schedule_new_directory_watches(session_id, &event);
        let normalized = normalize_event(&event);
        if normalized.is_empty() {
            return;
        }

        let (pending, git_root) =
            {
                let Ok(mut sessions) = self.sessions.lock() else {
                    return;
                };
                let Some(origin) = sessions.get(session_id) else {
                    return;
                };
                if origin.watcher.is_none() {
                    return;
                }
                let origin_root = origin.canonical_root.clone();
                let mut pending = Vec::new();
                let mut git_root = None;

                for normalized_event in normalized {
                    let path = absolute_event_path(&origin_root, &normalized_event.path);
                    let previous_path = normalized_event
                        .previous_path
                        .as_ref()
                        .map(|path| absolute_event_path(&origin_root, path));
                    if !is_file_event(&path, normalized_event.operation)
                        || !allowed_path(&origin_root, &path)
                    {
                        continue;
                    }
                    if let Some(previous_path) = previous_path.as_ref() {
                        if !allowed_path(&origin_root, previous_path) {
                            continue;
                        }
                    }

                    // Git totals describe the folder, even when a shared
                    // watcher cannot attribute this change to one terminal.
                    git_root = Some(origin_root.clone());

                    // An event may be delivered to several overlapping watchers.
                    // Only the one possible owner may receive it.
                    let candidate_ids: Vec<&str> = sessions
                        .iter()
                        .filter(|(_, session)| {
                            session.watcher.is_some()
                                || is_live_activity_status(session.snapshot.status)
                        })
                        .filter(|(_, session)| {
                            path.starts_with(&session.canonical_root)
                                || previous_path.as_ref().is_some_and(|previous| {
                                    previous.starts_with(&session.canonical_root)
                                })
                        })
                        .map(|(id, _)| id.as_str())
                        .collect();
                    if candidate_ids.len() != 1 || candidate_ids[0] != session_id {
                        continue;
                    }

                    let now = now_millis();
                    let mut resolved_previous_path = previous_path;
                    let mut skip_duplicate_rename = false;
                    if normalized_event.operation == ActivityOperation::Rename {
                        let Some(session) = sessions.get_mut(session_id) else {
                            continue;
                        };
                        if session
                            .pending_rename
                            .as_ref()
                            .is_some_and(|(_, at)| now.saturating_sub(*at) > FILE_EVENT_COALESCE_MS)
                        {
                            session.pending_rename = None;
                        }
                        if session.last_rename.as_ref().is_some_and(|(_, _, at)| {
                            now.saturating_sub(*at) > FILE_EVENT_COALESCE_MS
                        }) {
                            session.last_rename = None;
                        }

                        match normalized_event.rename_mode {
                            Some(RenameMode::From) if resolved_previous_path.is_none() => {
                                session.pending_rename = Some((path, now));
                                continue;
                            }
                            Some(RenameMode::To) if resolved_previous_path.is_none() => {
                                if let Some((from, at)) = session.pending_rename.take() {
                                    if now.saturating_sub(at) <= FILE_EVENT_COALESCE_MS {
                                        resolved_previous_path = Some(from.clone());
                                        session.last_rename = Some((from, path.clone(), now));
                                    }
                                }
                            }
                            Some(RenameMode::Both) => {
                                if let Some(previous) = resolved_previous_path.as_ref() {
                                    if session.last_rename.as_ref().is_some_and(
                                        |(last_previous, last_path, _)| {
                                            last_previous == previous && last_path == &path
                                        },
                                    ) {
                                        skip_duplicate_rename = true;
                                    } else {
                                        session.pending_rename = None;
                                        session.last_rename =
                                            Some((previous.clone(), path.clone(), now));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if skip_duplicate_rename {
                        continue;
                    }

                    let Some(relative_name) = relative_path(&origin_root, &path) else {
                        continue;
                    };
                    let relative_previous = resolved_previous_path
                        .as_ref()
                        .and_then(|previous| relative_path(&origin_root, previous));
                    let Some(session) = sessions.get_mut(session_id) else {
                        continue;
                    };
                    let existing = session.files.get(&relative_name);
                    let operation = merge_operation(
                        existing.map(|entry| entry.operation),
                        normalized_event.operation,
                    );
                    let duplicate_burst = existing.is_some_and(|entry| {
                        entry.operation == operation
                            && now.saturating_sub(entry.timestamp) <= FILE_EVENT_COALESCE_MS
                    });
                    let should_emit = if duplicate_burst {
                        session
                            .last_emitted
                            .get(&relative_name)
                            .is_none_or(|(_, emitted_at)| {
                                now.saturating_sub(*emitted_at) >= FILE_EVENT_EMIT_MS
                            })
                    } else {
                        true
                    };

                    if operation == ActivityOperation::Rename {
                        if let Some(previous) = relative_previous.as_ref() {
                            if previous != &relative_name {
                                session.files.remove(previous);
                            }
                        }
                    }
                    session.files.insert(
                        relative_name.clone(),
                        ActivityFile {
                            path: relative_name.clone(),
                            previous_path: relative_previous,
                            operation,
                            timestamp: now,
                        },
                    );
                    if let Some(removed) = trim_files(&mut session.files) {
                        session.last_emitted.remove(&removed);
                    }
                    session.snapshot.files = sorted_files(&session.files);
                    session.snapshot.active_file = Some(relative_name.clone());
                    refresh_current_task(session, now);
                    touch_snapshot(&mut session.snapshot);
                    git_root = Some(session.canonical_root.clone());
                    if should_emit {
                        session.last_emitted.insert(relative_name, (operation, now));
                        pending.push(emission_for(session));
                    }
                }
                (pending, git_root)
            };

        emit_all(pending);
        if let Some(root) = git_root {
            self.schedule_git(root);
        }
    }

    fn refresh_git(&self, root: &Path) {
        let summary = git::activity_summary(root);
        let pending = {
            let Ok(mut sessions) = self.sessions.lock() else {
                return;
            };
            let mut pending = Vec::new();
            for session in sessions.values_mut() {
                if session.canonical_root != root || session.snapshot.git == summary {
                    continue;
                }
                session.snapshot.git = summary.clone();
                touch_snapshot(&mut session.snapshot);
                pending.push(emission_for(session));
            }
            pending
        };
        emit_all(pending);
    }

    fn refresh_attribution_locked(
        &self,
        sessions: &mut HashMap<String, ActivitySession>,
    ) -> Vec<PendingEmission> {
        let active_roots: Vec<(String, PathBuf)> = sessions
            .iter()
            .filter(|(_, session)| is_live_activity_status(session.snapshot.status))
            .map(|(id, session)| (id.clone(), session.canonical_root.clone()))
            .collect();
        let mut pending = Vec::new();
        for session in sessions.values_mut() {
            let next = if !session.watcher_available {
                (
                    ActivityAttribution::Unavailable,
                    Some("Filesystem watching is unavailable for this working folder.".to_string()),
                )
            } else if active_roots.iter().any(|(id, root)| {
                id != &session.snapshot.session_id && roots_overlap(root, &session.canonical_root)
            }) {
                (
                    ActivityAttribution::Ambiguous,
                    Some(
                        "File changes are hidden while another terminal shares this working folder."
                            .to_string(),
                    ),
                )
            } else {
                (ActivityAttribution::Reliable, None)
            };
            if session.snapshot.attribution != next.0
                || session.snapshot.attribution_notice != next.1
            {
                session.snapshot.attribution = next.0;
                session.snapshot.attribution_notice = next.1;
                touch_snapshot(&mut session.snapshot);
                pending.push(emission_for(session));
            }
        }
        pending
    }

    fn schedule_new_directory_watches(&self, session_id: &str, event: &Event) {
        if !matches!(event.kind, EventKind::Create(_)) {
            return;
        }
        let root = {
            let Ok(sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get(session_id) else {
                return;
            };
            if session.watcher.is_none() {
                return;
            }
            session.canonical_root.clone()
        };
        for path in &event.paths {
            let path = absolute_event_path(&root, path);
            if should_watch_new_directory(&root, &path) {
                let _ = self.watch_adds.send((session_id.to_string(), path));
            }
        }
    }

    fn add_directory_watch(&self, session_id: &str, path: &Path) {
        let (root, watcher) = {
            let Ok(sessions) = self.sessions.lock() else {
                return;
            };
            let Some(session) = sessions.get(session_id) else {
                return;
            };
            (session.canonical_root.clone(), session.watcher.clone())
        };
        if !should_watch_new_directory(&root, path) {
            return;
        }
        if let Some(watcher) = watcher {
            if let Ok(mut watcher) = watcher.lock() {
                let _ = watcher.watch(path, RecursiveMode::Recursive);
            }
        }
    }
}

struct PendingEmission {
    emitter: Arc<dyn ActivityEmitter>,
    snapshot: TerminalActivitySnapshot,
}

fn emission_for(session: &ActivitySession) -> PendingEmission {
    PendingEmission {
        emitter: Arc::clone(&session.emitter),
        snapshot: session.snapshot.clone(),
    }
}

fn emit_all(pending: Vec<PendingEmission>) {
    for pending in pending {
        pending.emitter.emit(pending.snapshot);
    }
}

fn make_watcher(manager: &Arc<ActivityManager>, root: &Path) -> Option<RecommendedWatcher> {
    let weak = Arc::downgrade(manager);
    let watched_root = root.to_path_buf();
    let mut watcher = RecommendedWatcher::new(
        move |result| {
            if let Some(manager) = weak.upgrade() {
                manager.handle_root_notify(&watched_root, result);
            }
        },
        Config::default(),
    )
    .ok()?;
    let targets = activity_watch_targets(root);
    if targets.is_empty() {
        return None;
    }
    watcher.watch(&targets[0].0, targets[0].1).ok()?;
    for (path, mode) in targets.into_iter().skip(1) {
        let _ = watcher.watch(&path, mode);
    }
    Some(watcher)
}

/// Root files plus each non-ignored subdirectory.
///
/// `notify` has no ignore list. A recursive watch on the project root still
/// sees every `node_modules` / `target` / `.git` event, and on a large
/// workspace that flood is a core of CPU all by itself. New top-level folders
/// created after start are missed until the session restarts.
fn activity_watch_targets(root: &Path) -> Vec<(PathBuf, RecursiveMode)> {
    let mut targets = vec![(root.to_path_buf(), RecursiveMode::NonRecursive)];
    let Ok(entries) = fs::read_dir(root) else {
        return targets;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if is_ignored_directory_name(&entry.file_name()) {
            continue;
        }
        targets.push((path, RecursiveMode::Recursive));
    }
    targets
}

fn is_ignored_directory_name(name: &OsStr) -> bool {
    IGNORED_DIRECTORY_NAMES
        .iter()
        .any(|ignored| name == OsStr::new(ignored))
}

fn git_worker(weak: Weak<ActivityManager>, receiver: Receiver<GitCheckRequest>) {
    let mut pending: HashMap<PathBuf, u64> = HashMap::new();
    loop {
        if pending.is_empty() {
            match receiver.recv() {
                Ok(request) => merge_git_request(&mut pending, request),
                Err(_) => return,
            }
            continue;
        }

        let next = pending
            .iter()
            .min_by_key(|(_, due_at)| **due_at)
            .map(|(root, due_at)| (root.clone(), *due_at));
        let Some((root, due_at)) = next else {
            continue;
        };
        let now = now_millis();
        if due_at <= now {
            pending.remove(&root);
            let Some(manager) = weak.upgrade() else {
                return;
            };
            manager.refresh_git(&root);
            continue;
        }

        match receiver.recv_timeout(Duration::from_millis(due_at - now)) {
            Ok(request) => merge_git_request(&mut pending, request),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn extra_watch_worker(weak: Weak<ActivityManager>, receiver: Receiver<(String, PathBuf)>) {
    while let Ok((session_id, path)) = receiver.recv() {
        let Some(manager) = weak.upgrade() else {
            return;
        };
        manager.add_directory_watch(&session_id, &path);
    }
}

fn should_watch_new_directory(root: &Path, path: &Path) -> bool {
    path.is_dir()
        && path.parent() == Some(root)
        && allowed_path(root, path)
        && path
            .file_name()
            .is_some_and(|name| !is_ignored_directory_name(name))
}

fn command_worker(weak: Weak<ActivityManager>, receiver: Receiver<()>) {
    let mut system = System::new();
    let mut next_refresh = Instant::now();
    loop {
        let Some(manager) = weak.upgrade() else {
            return;
        };
        if !manager.window_focused() || !manager.has_live_process_sessions() {
            match receiver.recv() {
                Ok(()) => {
                    // A new session or foreground return gets a fresh process
                    // snapshot promptly; background wakes never scan.
                    if manager.window_focused() {
                        next_refresh = Instant::now();
                    }
                    continue;
                }
                Err(_) => return,
            }
        }

        let now = Instant::now();
        if now >= next_refresh {
            manager.refresh_commands(&mut system);
            next_refresh = Instant::now() + Duration::from_millis(COMMAND_POLL_MS);
        }
        let wait = next_refresh.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(wait) {
            Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn process_tree_pids(system: &System, root: Pid) -> Vec<Pid> {
    if system.process(root).is_none() {
        return Vec::new();
    }
    let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
    for (pid, process) in system.processes() {
        if let Some(parent) = process.parent() {
            children.entry(parent).or_default().push(*pid);
        }
    }
    let mut pids = vec![root];
    let mut stack = vec![root];
    let mut seen = std::collections::HashSet::new();
    seen.insert(root);
    while let Some(pid) = stack.pop() {
        if let Some(descendants) = children.get(&pid) {
            for child in descendants {
                if seen.insert(*child) {
                    pids.push(*child);
                    stack.push(*child);
                }
            }
        }
    }
    pids
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProcessCommand {
    text: String,
    score: u8,
    depth: usize,
    started_at: u64,
}

fn command_for_process_tree(system: &System, root: Pid) -> Option<String> {
    system.process(root)?;

    let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
    for (pid, process) in system.processes() {
        if let Some(parent) = process.parent() {
            children.entry(parent).or_default().push(*pid);
        }
    }

    let mut queue = vec![(root, 0_usize)];
    let mut seen = std::collections::HashSet::new();
    let mut candidates = Vec::new();
    while let Some((pid, depth)) = queue.pop() {
        if !seen.insert(pid) {
            continue;
        }
        if depth > 0 {
            if let Some(process) = system.process(pid) {
                // Skip the persistent service itself, but still visit children:
                // a tool server can launch an actual user command.
                if !is_activity_helper(
                    &process
                        .cmd()
                        .iter()
                        .map(|arg| arg.to_string_lossy().into_owned())
                        .collect::<Vec<_>>(),
                ) {
                    if let Some(command) = process_command(process, depth) {
                        candidates.push(command);
                    }
                }
            }
        }
        if let Some(descendants) = children.get(&pid) {
            queue.extend(descendants.iter().copied().map(|child| (child, depth + 1)));
        }
    }

    pick_best_command(candidates)
}

fn pick_best_command(mut candidates: Vec<ProcessCommand>) -> Option<String> {
    candidates.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.depth.cmp(&right.depth))
            .then_with(|| right.started_at.cmp(&left.started_at))
            .then_with(|| left.text.cmp(&right.text))
    });
    candidates
        .into_iter()
        .next()
        .map(|candidate| candidate.text)
}

fn is_activity_helper(args: &[String]) -> bool {
    args.iter().any(|arg| {
        let name = Path::new(arg)
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("");
        matches!(
            name,
            "playwright-mcp" | "mcp-server" | "mcp-server-filesystem"
        ) || (name == "kernel.js" && args.iter().any(|arg| arg == "--experimental-vm-modules"))
            || arg.contains("/@playwright/mcp/")
            || arg.contains("/@modelcontextprotocol/")
    })
}

fn process_command(process: &sysinfo::Process, depth: usize) -> Option<ProcessCommand> {
    let args = process
        .cmd()
        .iter()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    if args.is_empty() {
        return None;
    }

    let executable = process
        .exe()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .or_else(|| {
            args.first()
                .and_then(|arg| Path::new(arg).file_name())
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let executable = executable.to_ascii_lowercase();
    let started_at = process.start_time();

    if is_shell_name(&executable) {
        let command = args.windows(2).find_map(|pair| {
            is_shell_command_flag(&pair[0]).then(|| normalize_command_text(&pair[1]))
        })?;
        if command.is_empty() {
            return None;
        }
        return Some(ProcessCommand {
            text: command,
            score: 100,
            depth,
            started_at,
        });
    }

    let Some(score) = command_score(&executable) else {
        return None;
    };
    let mut display = args;
    if let Some(first) = display.first_mut() {
        let basename = Path::new(first)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| first.clone());
        *first = basename;
    }
    let command = normalize_command_text(&display.join(" "));
    (!command.is_empty()).then_some(ProcessCommand {
        text: command,
        score,
        depth,
        started_at,
    })
}

fn is_shell_name(name: &str) -> bool {
    matches!(
        name,
        "ash"
            | "bash"
            | "cmd"
            | "dash"
            | "fish"
            | "ksh"
            | "nu"
            | "powershell"
            | "pwsh"
            | "sh"
            | "tcsh"
            | "zsh"
    )
}

fn is_shell_command_flag(flag: &str) -> bool {
    flag.len() >= 2 && flag.starts_with('-') && !flag.starts_with("--") && flag[1..].contains('c')
}

fn is_agent_cli_name(name: &str) -> bool {
    matches!(
        name,
        "aider"
            | "amp"
            | "claude"
            | "claude-code"
            | "codex"
            | "continue"
            | "copilot"
            | "cursor"
            | "cursor-agent"
            | "gemini"
            | "grok"
            | "grok-cli"
            | "opencode"
            | "proofstack"
            | "qwen"
            | "windsurf"
    )
}

fn is_noise_process_name(name: &str) -> bool {
    matches!(
        name,
        "getty" | "less" | "login" | "man" | "more" | "most" | "nvm" | "pager" | "ssh-agent"
    )
}

fn is_known_tool_name(name: &str) -> bool {
    matches!(
        name,
        "awk"
            | "bazel"
            | "black"
            | "bundle"
            | "bun"
            | "bunx"
            | "cargo"
            | "cat"
            | "cc"
            | "clang"
            | "clang++"
            | "cmake"
            | "composer"
            | "cp"
            | "curl"
            | "deno"
            | "docker"
            | "dotnet"
            | "eslint"
            | "ffmpeg"
            | "find"
            | "g++"
            | "gcc"
            | "gem"
            | "git"
            | "go"
            | "gradle"
            | "grep"
            | "hyperframes"
            | "java"
            | "jest"
            | "jq"
            | "just"
            | "make"
            | "mkdir"
            | "mv"
            | "mvn"
            | "mypy"
            | "next"
            | "node"
            | "npm"
            | "npx"
            | "perl"
            | "php"
            | "pip"
            | "pip3"
            | "pipx"
            | "pnpm"
            | "pnpx"
            | "podman"
            | "poetry"
            | "prettier"
            | "pytest"
            | "python"
            | "python3"
            | "rails"
            | "rake"
            | "rg"
            | "rm"
            | "ruby"
            | "ruff"
            | "rustc"
            | "rustfmt"
            | "rustup"
            | "sed"
            | "sleep"
            | "sudo"
            | "swift"
            | "swiftc"
            | "tar"
            | "task"
            | "tauri"
            | "touch"
            | "tsc"
            | "uv"
            | "uvx"
            | "vite"
            | "vitest"
            | "wasm-pack"
            | "webpack"
            | "wget"
            | "xcodebuild"
            | "yarn"
    )
}

fn command_score(name: &str) -> Option<u8> {
    if is_agent_cli_name(name) || is_noise_process_name(name) {
        return None;
    }
    if is_known_tool_name(name) {
        Some(70)
    } else {
        Some(40)
    }
}

fn normalize_command_text(text: &str) -> String {
    let normalized = text
        .replace(['\r', '\n', '\t'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_command(&normalized)
}

fn normalize_task_summary(value: &str) -> Result<Option<String>, String> {
    let summary = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if summary.is_empty() {
        return Ok(None);
    }
    if summary.chars().count() > MAX_TASK_SUMMARY_CHARS {
        return Err(format!(
            "Keep the terminal summary to {MAX_TASK_SUMMARY_CHARS} characters or fewer."
        ));
    }
    Ok(Some(summary))
}

fn bounded_task_summary(value: String) -> String {
    if value.chars().count() <= MAX_TASK_SUMMARY_CHARS {
        return value;
    }
    let mut bounded = value
        .chars()
        .take(MAX_TASK_SUMMARY_CHARS.saturating_sub(1))
        .collect::<String>();
    bounded.push('…');
    bounded
}

/// Turns the strongest live evidence for one session into a short header line.
/// This is intentionally deterministic and local: no extra model process needs
/// to be spawned every time a file changes or a command starts.
fn automatic_task_summary(snapshot: &TerminalActivitySnapshot, now: u64) -> Option<String> {
    if !is_live_activity_status(snapshot.status) {
        return None;
    }
    if snapshot.current_command_status == Some(ActivityCommandStatus::Running) {
        if let Some(command) = snapshot.current_command.as_deref() {
            let command = crate::credentials::redact(command);
            if !command.trim().is_empty() {
                return Some(bounded_task_summary(format!("Running {command}")));
            }
        }
    }
    if let Some(file) = snapshot
        .files
        .first()
        .filter(|file| now.saturating_sub(file.timestamp) <= RECENT_FILE_TASK_MS)
    {
        let verb = match file.operation {
            ActivityOperation::Edit => "Editing",
            ActivityOperation::Create => "Creating",
            ActivityOperation::Delete => "Deleted",
            ActivityOperation::Rename => "Renamed",
        };
        return Some(bounded_task_summary(format!("{verb} {}", file.path)));
    }
    None
}

fn refresh_current_task(session: &mut ActivitySession, now: u64) -> bool {
    let next = session
        .manual_task
        .clone()
        .or_else(|| automatic_task_summary(&session.snapshot, now));
    if session.snapshot.current_task == next {
        return false;
    }
    session.snapshot.current_task = next;
    true
}

fn truncate_command(text: &str) -> String {
    if text.chars().count() <= MAX_COMMAND_LENGTH {
        return text.to_string();
    }
    let mut truncated = text
        .chars()
        .take(MAX_COMMAND_LENGTH - 1)
        .collect::<String>();
    truncated.push('…');
    truncated
}

fn trim_command_carry(carry: &mut String) {
    if carry.len() <= MAX_COMMAND_CARRY {
        return;
    }
    let overflow = carry.len() - MAX_COMMAND_CARRY;
    let cut = carry
        .char_indices()
        .find_map(|(index, _)| (index >= overflow).then_some(index))
        .unwrap_or(carry.len());
    carry.drain(..cut);
}

fn parse_output_command(line: &str) -> Option<(String, ActivityCommandStatus)> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }

    for marker in ["Bash(", "bash(", "Shell(", "shell(", "Exec(", "exec("] {
        if let Some(start) = line.find(marker) {
            let inner = line[start + marker.len()..]
                .trim()
                .trim_end_matches(')')
                .trim_matches('`')
                .trim();
            let command = normalize_command_text(&extract_named_command(inner));
            if !command.is_empty() {
                return Some((command, ActivityCommandStatus::Running));
            }
        }
    }

    for (marker, status) in [
        ("• Ran ", ActivityCommandStatus::LastObserved),
        ("· Ran ", ActivityCommandStatus::LastObserved),
        ("Ran ", ActivityCommandStatus::LastObserved),
        ("Executed ", ActivityCommandStatus::LastObserved),
        ("executed ", ActivityCommandStatus::LastObserved),
        ("Running ", ActivityCommandStatus::Running),
        ("running ", ActivityCommandStatus::Running),
        ("Executing ", ActivityCommandStatus::Running),
        ("executing ", ActivityCommandStatus::Running),
        ("Command: ", ActivityCommandStatus::Running),
        ("command: ", ActivityCommandStatus::Running),
        ("exec: ", ActivityCommandStatus::Running),
        ("Exec: ", ActivityCommandStatus::Running),
        ("$ ", ActivityCommandStatus::Running),
        ("# ", ActivityCommandStatus::Running),
        ("% ", ActivityCommandStatus::Running),
    ] {
        if let Some(command) = line.strip_prefix(marker) {
            let command = normalize_command_text(command.trim_matches('`'));
            if !command.is_empty() {
                return Some((command, status));
            }
        }
    }
    None
}

fn extract_named_command(inner: &str) -> String {
    for prefix in ["command:", "command =", "command=", "cmd:", "cmd="] {
        if let Some(index) = inner.to_ascii_lowercase().find(prefix) {
            return inner[index + prefix.len()..]
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string();
        }
    }
    inner.to_string()
}

fn strip_terminal_sequences(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if character != '\u{1b}' {
            output.push(if character == '\r' { '\n' } else { character });
            continue;
        }

        match chars.next() {
            Some('[') => {
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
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
            Some(_) | None => {}
        }
    }
    output
}

fn merge_git_request(pending: &mut HashMap<PathBuf, u64>, request: GitCheckRequest) {
    pending
        .entry(request.root)
        .and_modify(|due_at| *due_at = (*due_at).max(request.due_at))
        .or_insert(request.due_at);
}

fn status_for(status: RuntimeSessionStatus) -> ActivityStatus {
    match status {
        RuntimeSessionStatus::Preparing
        | RuntimeSessionStatus::WaitingForConfirmation
        | RuntimeSessionStatus::Starting => ActivityStatus::Starting,
        RuntimeSessionStatus::Running => ActivityStatus::Working,
        RuntimeSessionStatus::Stopping => ActivityStatus::Stopping,
        RuntimeSessionStatus::Stopped => ActivityStatus::Stopped,
        RuntimeSessionStatus::Completed => ActivityStatus::Completed,
        RuntimeSessionStatus::Failed => ActivityStatus::Failed,
    }
}

fn is_live_activity_status(status: ActivityStatus) -> bool {
    matches!(
        status,
        ActivityStatus::Starting | ActivityStatus::Working | ActivityStatus::Stopping
    )
}

fn is_terminal_runtime_status(status: RuntimeSessionStatus) -> bool {
    matches!(
        status,
        RuntimeSessionStatus::Stopped
            | RuntimeSessionStatus::Completed
            | RuntimeSessionStatus::Failed
    )
}

fn touch_snapshot(snapshot: &mut TerminalActivitySnapshot) {
    snapshot.updated_at = now_millis();
    snapshot.revision = snapshot.revision.saturating_add(1);
}

fn normalize_event(event: &Event) -> Vec<NormalizedFileEvent> {
    let rename_mode = match event.kind {
        EventKind::Modify(ModifyKind::Name(mode)) => Some(mode),
        _ => None,
    };
    let operation = match event.kind {
        EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder) => {
            return Vec::new()
        }
        EventKind::Create(_) => ActivityOperation::Create,
        EventKind::Remove(_) => ActivityOperation::Delete,
        EventKind::Modify(ModifyKind::Name(_)) => ActivityOperation::Rename,
        EventKind::Modify(_) => ActivityOperation::Edit,
        EventKind::Access(_) | EventKind::Any | EventKind::Other => return Vec::new(),
    };

    if operation == ActivityOperation::Rename && event.paths.len() > 1 {
        return vec![NormalizedFileEvent {
            path: event.paths[event.paths.len() - 1].clone(),
            previous_path: event.paths.first().cloned(),
            operation,
            rename_mode: Some(RenameMode::Both),
        }];
    }

    event
        .paths
        .iter()
        .cloned()
        .map(|path| NormalizedFileEvent {
            path,
            previous_path: None,
            operation,
            rename_mode,
        })
        .collect()
}

fn merge_operation(
    previous: Option<ActivityOperation>,
    incoming: ActivityOperation,
) -> ActivityOperation {
    match (previous, incoming) {
        (_, ActivityOperation::Delete) => ActivityOperation::Delete,
        (Some(ActivityOperation::Create), ActivityOperation::Edit) => ActivityOperation::Create,
        (Some(ActivityOperation::Rename), ActivityOperation::Edit | ActivityOperation::Create) => {
            ActivityOperation::Rename
        }
        (Some(ActivityOperation::Delete), next) => next,
        (_, next) => next,
    }
}

fn absolute_event_path(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn is_file_event(path: &Path, operation: ActivityOperation) -> bool {
    if matches!(operation, ActivityOperation::Delete) {
        return true;
    }
    fs::metadata(path)
        .map(|metadata| !metadata.is_dir())
        .unwrap_or(true)
}

fn allowed_path(root: &Path, path: &Path) -> bool {
    let Some(relative) = path.strip_prefix(root).ok() else {
        return false;
    };
    !relative.as_os_str().is_empty()
        && !relative.components().any(|component| match component {
            Component::Normal(name) => IGNORED_DIRECTORY_NAMES
                .iter()
                .any(|ignored| name == OsStr::new(ignored)),
            _ => true,
        })
}

fn relative_path(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    if relative.as_os_str().is_empty() {
        return None;
    }
    if relative.components().any(|component| {
        matches!(
            component,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return None;
    }
    let path = relative.to_string_lossy().replace('\\', "/");
    (!path.is_empty()).then_some(path)
}

fn sorted_files(files: &HashMap<String, ActivityFile>) -> Vec<ActivityFile> {
    let mut files: Vec<_> = files.values().cloned().collect();
    files.sort_by(|left, right| {
        right
            .timestamp
            .cmp(&left.timestamp)
            .then_with(|| left.path.cmp(&right.path))
    });
    files.truncate(MAX_ACTIVITY_FILES);
    files
}

fn trim_files(files: &mut HashMap<String, ActivityFile>) -> Option<String> {
    if files.len() <= MAX_ACTIVITY_FILES {
        return None;
    }
    if let Some(oldest) = files
        .iter()
        .min_by_key(|(_, file)| file.timestamp)
        .map(|(path, _)| path.clone())
    {
        files.remove(&oldest);
        return Some(oldest);
    }
    None
}

fn roots_overlap(left: &Path, right: &Path) -> bool {
    left.starts_with(right) || right.starts_with(left)
}

fn prune_finished_sessions(sessions: &mut HashMap<String, ActivitySession>) {
    while sessions.len() > MAX_ACTIVITY_SESSIONS {
        let oldest_finished = sessions
            .iter()
            .filter(|(_, session)| {
                session.watcher.is_none()
                    && matches!(
                        session.snapshot.status,
                        ActivityStatus::Stopped
                            | ActivityStatus::Completed
                            | ActivityStatus::Failed
                    )
            })
            .min_by_key(|(_, session)| session.snapshot.updated_at)
            .map(|(session_id, _)| session_id.clone());
        let Some(session_id) = oldest_finished else {
            break;
        };
        sessions.remove(&session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::AgentRole;
    use crate::testutil::TempDir;
    use notify::event::{DataChange, EventKind, MetadataKind, RenameMode};
    use std::sync::Mutex as StdMutex;

    #[derive(Default)]
    struct RecordingEmitter {
        snapshots: StdMutex<Vec<TerminalActivitySnapshot>>,
    }

    impl ActivityEmitter for RecordingEmitter {
        fn emit(&self, snapshot: TerminalActivitySnapshot) {
            self.snapshots.lock().unwrap().push(snapshot);
        }
    }

    fn test_record(id: &str, root: &Path) -> RuntimeSessionRecord {
        RuntimeSessionRecord {
            id: id.to_string(),
            project_id: format!("project-{id}"),
            task_id: None,
            agent_role: AgentRole::Builder,
            runtime_id: "test-runtime".to_string(),
            runtime_name: "Test runtime".to_string(),
            runtime_version: None,
            executable_path: "/bin/sh".to_string(),
            working_directory: Some(root.to_string_lossy().into_owned()),
            status: RuntimeSessionStatus::Running,
            started_at: Some(now_millis()),
            completed_at: None,
            exit_code: None,
            termination_reason: None,
            terminal_columns: 80,
            terminal_rows: 24,
            parent_session_id: None,
            agent_run_id: None,
            workspace_configuration_id: Some("workspace-test".to_string()),
            terminal_configuration_id: Some(format!("terminal-{id}")),
            transport: SessionTransport::Pty,
        }
    }

    #[test]
    fn command_polling_tracks_whether_the_window_is_focused() {
        let manager = ActivityManager::new();
        assert!(manager.window_focused());

        manager.set_window_focused(false);
        assert!(!manager.window_focused());

        manager.set_window_focused(true);
        assert!(manager.window_focused());
    }

    #[test]
    fn normalizes_create_edit_delete_and_rename() {
        let mut created = Event::new(EventKind::Create(CreateKind::File));
        created.paths.push(PathBuf::from("src/new.ts"));
        assert_eq!(
            normalize_event(&created)[0].operation,
            ActivityOperation::Create
        );

        let mut edited = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)));
        edited.paths.push(PathBuf::from("src/new.ts"));
        assert_eq!(
            normalize_event(&edited)[0].operation,
            ActivityOperation::Edit
        );

        let mut renamed = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::Both)));
        renamed.paths.push(PathBuf::from("src/old.ts"));
        renamed.paths.push(PathBuf::from("src/new.ts"));
        let renamed = &normalize_event(&renamed)[0];
        assert_eq!(renamed.operation, ActivityOperation::Rename);
        assert_eq!(renamed.previous_path, Some(PathBuf::from("src/old.ts")));

        let from = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
            .add_path(PathBuf::from("src/old.ts"));
        assert_eq!(
            normalize_event(&from)[0].rename_mode,
            Some(RenameMode::From)
        );
        let to = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::To)))
            .add_path(PathBuf::from("src/new.ts"));
        assert_eq!(normalize_event(&to)[0].rename_mode, Some(RenameMode::To));

        let mut deleted = Event::new(EventKind::Remove(RemoveKind::File));
        deleted.paths.push(PathBuf::from("src/new.ts"));
        assert_eq!(
            normalize_event(&deleted)[0].operation,
            ActivityOperation::Delete
        );
    }

    #[test]
    fn ignores_generated_directories_and_non_mutating_events() {
        let root = Path::new("/workspace");
        assert!(!allowed_path(
            root,
            Path::new("/workspace/node_modules/pkg/a.js")
        ));
        assert!(!allowed_path(root, Path::new("/workspace/.git/index")));
        assert!(!allowed_path(
            root,
            Path::new("/workspace/target/debug/app")
        ));
        assert!(allowed_path(root, Path::new("/workspace/src/app.ts")));

        let access = Event::new(EventKind::Access(notify::event::AccessKind::Close(
            notify::event::AccessMode::Any,
        )));
        assert!(normalize_event(&access).is_empty());
        let mut metadata = Event::new(EventKind::Modify(ModifyKind::Metadata(
            MetadataKind::WriteTime,
        )));
        metadata.paths.push(PathBuf::from("src/app.ts"));
        assert_eq!(normalize_event(&metadata).len(), 1);
    }

    #[test]
    fn recursive_watches_skip_generated_directories() {
        let root = TempDir::new("activity-watch-targets");
        fs::create_dir(root.path().join("src")).unwrap();
        fs::create_dir(root.path().join("node_modules")).unwrap();
        fs::create_dir(root.path().join("target")).unwrap();
        fs::create_dir(root.path().join(".git")).unwrap();
        fs::write(root.path().join("README.md"), "hi").unwrap();

        let targets = activity_watch_targets(root.path());
        let recursive: Vec<_> = targets
            .iter()
            .filter(|(_, mode)| *mode == RecursiveMode::Recursive)
            .map(|(path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(recursive, vec!["src".to_string()]);
        assert!(targets
            .iter()
            .any(|(path, mode)| path == root.path() && *mode == RecursiveMode::NonRecursive));
    }

    #[test]
    fn has_session_is_true_without_cloning_the_snapshot() {
        let root = TempDir::new("activity-has-session");
        let manager = ActivityManager::new();
        assert!(!manager.has_session("one"));
        manager.start_with_emitter(
            &test_record("one", root.path()),
            Arc::new(RecordingEmitter::default()),
            root.path().to_path_buf(),
        );
        assert!(manager.has_session("one"));
        assert!(!manager.has_session("missing"));
    }

    #[test]
    fn same_or_nested_roots_are_attribution_ambiguous() {
        assert!(roots_overlap(
            Path::new("/workspace"),
            Path::new("/workspace")
        ));
        assert!(roots_overlap(
            Path::new("/workspace"),
            Path::new("/workspace/packages/app")
        ));
        assert!(!roots_overlap(
            Path::new("/workspace-one"),
            Path::new("/workspace-two")
        ));
    }

    #[test]
    fn duplicate_operations_coalesce_without_losing_semantics() {
        assert_eq!(
            merge_operation(Some(ActivityOperation::Create), ActivityOperation::Edit),
            ActivityOperation::Create
        );
        assert_eq!(
            merge_operation(Some(ActivityOperation::Edit), ActivityOperation::Delete),
            ActivityOperation::Delete
        );
        assert_eq!(
            merge_operation(Some(ActivityOperation::Rename), ActivityOperation::Edit),
            ActivityOperation::Rename
        );
    }

    #[test]
    fn command_output_markers_are_normalized_without_cross_session_state() {
        assert_eq!(
            parse_output_command("⏺ Bash(npm run test)"),
            Some(("npm run test".to_string(), ActivityCommandStatus::Running))
        );
        assert_eq!(
            parse_output_command("• Ran `git diff --numstat`"),
            Some((
                "git diff --numstat".to_string(),
                ActivityCommandStatus::LastObserved
            ))
        );
        assert_eq!(
            parse_output_command("$ cargo check"),
            Some(("cargo check".to_string(), ActivityCommandStatus::Running))
        );
        assert_eq!(parse_output_command("ordinary agent prose"), None);
    }

    #[test]
    fn command_output_sequences_are_removed_before_parsing() {
        let clean = strip_terminal_sequences("\u{1b}[32m• Ran npm test\u{1b}[0m\r\n");
        assert_eq!(clean, "• Ran npm test\n\n");
        assert_eq!(
            parse_output_command(clean.lines().next().unwrap()),
            Some(("npm test".to_string(), ActivityCommandStatus::LastObserved))
        );
    }

    #[test]
    fn command_observation_stays_on_the_exact_terminal_session() {
        let first_root = TempDir::new("command-pane-one");
        let second_root = TempDir::new("command-pane-two");
        let manager = ActivityManager::new();
        let first_emitter = Arc::new(RecordingEmitter::default());
        let second_emitter = Arc::new(RecordingEmitter::default());
        manager.start_with_emitter(
            &test_record("one", first_root.path()),
            Arc::clone(&first_emitter) as Arc<dyn ActivityEmitter>,
            first_root.path().to_path_buf(),
        );
        manager.start_with_emitter(
            &test_record("two", second_root.path()),
            Arc::clone(&second_emitter) as Arc<dyn ActivityEmitter>,
            second_root.path().to_path_buf(),
        );

        manager.observe_output("one", "• Ran npm test\n");
        manager.observe_output("two", "• Ran cargo check\n");

        let first = first_emitter
            .snapshots
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        let second = second_emitter
            .snapshots
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(first.current_command.as_deref(), Some("npm test"));
        assert_eq!(second.current_command.as_deref(), Some("cargo check"));
        assert_ne!(first.current_command, second.current_command);
    }

    #[test]
    fn live_task_summary_stays_on_the_exact_terminal_session() {
        let first_root = TempDir::new("summary-pane-one");
        let second_root = TempDir::new("summary-pane-two");
        let manager = ActivityManager::new();
        manager.start_with_emitter(
            &test_record("one", first_root.path()),
            Arc::new(RecordingEmitter::default()),
            first_root.path().to_path_buf(),
        );
        manager.start_with_emitter(
            &test_record("two", second_root.path()),
            Arc::new(RecordingEmitter::default()),
            second_root.path().to_path_buf(),
        );

        manager.observe_output("one", "$ npm test\n");
        manager.observe_output("two", "$ cargo check\n");

        assert_eq!(
            manager.snapshot("one").unwrap().current_task.as_deref(),
            None
        );
        assert_eq!(
            manager.snapshot("two").unwrap().current_task.as_deref(),
            None
        );
    }

    #[test]
    fn manual_task_summary_wins_until_the_user_clears_it() {
        let root = TempDir::new("manual-summary");
        let manager = ActivityManager::new();
        manager.start_with_emitter(
            &test_record("manual", root.path()),
            Arc::new(RecordingEmitter::default()),
            root.path().to_path_buf(),
        );
        manager.observe_output("manual", "$ npm test\n");

        manager
            .set_manual_task("manual", Some("  Checking   the auth flow  "))
            .unwrap();
        manager.observe_output("manual", "$ cargo check\n");
        assert_eq!(
            manager.snapshot("manual").unwrap().current_task.as_deref(),
            Some("Checking the auth flow")
        );

        manager.set_manual_task("manual", None).unwrap();
        assert_eq!(
            manager.snapshot("manual").unwrap().current_task.as_deref(),
            None
        );
    }

    #[test]
    fn printed_commands_are_historical_and_cannot_overwrite_live_process_evidence() {
        let root = TempDir::new("command-evidence");
        let manager = ActivityManager::new();
        manager.start_with_emitter(
            &test_record("evidence", root.path()),
            Arc::new(RecordingEmitter::default()),
            root.path().to_path_buf(),
        );
        manager.observe_output("evidence", "Running npm test\n");
        assert_eq!(
            manager.snapshot("evidence").unwrap().current_command_status,
            Some(ActivityCommandStatus::LastObserved)
        );
        {
            let mut sessions = manager.sessions.lock().unwrap();
            let session = sessions.get_mut("evidence").unwrap();
            session.snapshot.current_command = Some("cargo check".into());
            session.snapshot.current_command_status = Some(ActivityCommandStatus::Running);
            refresh_current_task(session, now_millis());
            assert_eq!(
                session.snapshot.current_task.as_deref(),
                Some("Running cargo check")
            );
        }
        manager.observe_output("evidence", "• Ran npm test\n");
        assert_eq!(
            manager
                .snapshot("evidence")
                .unwrap()
                .current_command
                .as_deref(),
            Some("cargo check")
        );
        manager.stop("evidence", RuntimeSessionStatus::Completed);
        manager.observe_output("evidence", "Running npm test\n");
        let final_snapshot = manager.snapshot("evidence").unwrap();
        assert_eq!(
            final_snapshot.current_command.as_deref(),
            Some("cargo check")
        );
        assert_eq!(
            final_snapshot.current_command_status,
            Some(ActivityCommandStatus::LastObserved)
        );
        assert_eq!(final_snapshot.current_task, None);
    }

    #[test]
    fn persistent_helpers_are_excluded_without_hiding_project_commands() {
        let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_activity_helper(&args(&[
            "node",
            "/cache/node_modules/.bin/playwright-mcp"
        ])));
        assert!(is_activity_helper(&args(&[
            "node",
            "--experimental-vm-modules",
            "/tmp/kernel.js"
        ])));
        assert!(!is_activity_helper(&args(&["node", "src/kernel.js"])));
        assert!(!is_activity_helper(&args(&["npm", "test"])));
    }

    #[cfg(unix)]
    #[test]
    fn process_probe_reads_a_command_only_from_that_session_tree() {
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 3 & wait"])
            .spawn()
            .unwrap();
        let root = Pid::from_u32(child.id());
        let mut system = System::new();
        let mut found = None;
        for _ in 0..20 {
            system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
            );
            found = command_for_process_tree(&system, root);
            if found.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found.as_deref(), Some("sleep 3"));
    }

    #[cfg(unix)]
    #[test]
    fn live_process_completion_demotes_command_and_clears_task() {
        let root = TempDir::new("live-command-finish");
        let mut child = std::process::Command::new("/bin/sh")
            .args(["-c", "sleep 1 & wait"])
            .spawn()
            .unwrap();
        let manager = ActivityManager::new();
        manager.start_with_process(
            &test_record("live", root.path()),
            Arc::new(RecordingEmitter::default()),
            root.path().to_path_buf(),
            Some(child.id()),
        );
        let mut system = System::new();
        let mut observed = false;
        for _ in 0..20 {
            manager.refresh_commands(&mut system);
            let snapshot = manager.snapshot("live").unwrap();
            if snapshot.current_command_status == Some(ActivityCommandStatus::Running) {
                assert_eq!(snapshot.current_command.as_deref(), Some("sleep 1"));
                assert_eq!(snapshot.current_task.as_deref(), Some("Running sleep 1"));
                observed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        child.wait().unwrap();
        assert!(observed, "must observe the real child command");
        manager.refresh_commands(&mut system);
        let snapshot = manager.snapshot("live").unwrap();
        assert_eq!(
            snapshot.current_command_status,
            Some(ActivityCommandStatus::LastObserved)
        );
        assert_eq!(snapshot.current_task, None);
    }

    #[test]
    fn simultaneous_sessions_keep_distinct_worktree_events_in_their_own_snapshots() {
        let first_root = TempDir::new("activity-pane-one");
        let second_root = TempDir::new("activity-pane-two");
        let manager = ActivityManager::new();
        let first_emitter = Arc::new(RecordingEmitter::default());
        let second_emitter = Arc::new(RecordingEmitter::default());
        manager.start_with_emitter(
            &test_record("one", first_root.path()),
            Arc::clone(&first_emitter) as Arc<dyn ActivityEmitter>,
            first_root.path().to_path_buf(),
        );
        manager.start_with_emitter(
            &test_record("two", second_root.path()),
            Arc::clone(&second_emitter) as Arc<dyn ActivityEmitter>,
            second_root.path().to_path_buf(),
        );

        fs::write(first_root.path().join("one.ts"), "one").unwrap();
        fs::write(second_root.path().join("two.ts"), "two").unwrap();

        let saw_both = (0..120).any(|_| {
            let first_has_file = first_emitter
                .snapshots
                .lock()
                .unwrap()
                .iter()
                .any(|snapshot| snapshot.files.iter().any(|file| file.path == "one.ts"));
            let second_has_file = second_emitter
                .snapshots
                .lock()
                .unwrap()
                .iter()
                .any(|snapshot| snapshot.files.iter().any(|file| file.path == "two.ts"));
            if first_has_file && second_has_file {
                return true;
            }
            std::thread::sleep(Duration::from_millis(25));
            false
        });
        assert!(saw_both, "both activity watchers observed their own writes");

        let first_files: Vec<String> = first_emitter
            .snapshots
            .lock()
            .unwrap()
            .iter()
            .flat_map(|snapshot| snapshot.files.iter().map(|file| file.path.clone()))
            .collect();
        let second_files: Vec<String> = second_emitter
            .snapshots
            .lock()
            .unwrap()
            .iter()
            .flat_map(|snapshot| snapshot.files.iter().map(|file| file.path.clone()))
            .collect();
        assert!(first_files.iter().all(|path| path != "two.ts"));
        assert!(second_files.iter().all(|path| path != "one.ts"));
    }

    #[test]
    fn concurrent_sessions_share_one_folder_watcher_and_reuse_registration() {
        let root = TempDir::new("activity-shared-watcher");
        let manager = ActivityManager::new();
        let barrier = Arc::new(std::sync::Barrier::new(12));
        let handles: Vec<_> = (0..12)
            .map(|index| {
                let manager = Arc::clone(&manager);
                let barrier = Arc::clone(&barrier);
                let root = root.path().to_path_buf();
                thread::spawn(move || {
                    barrier.wait();
                    manager.start_with_emitter(
                        &test_record(&format!("shared-{index}"), &root),
                        Arc::new(RecordingEmitter::default()),
                        root,
                    );
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let watcher = {
            let sessions = manager.sessions.lock().unwrap();
            let watcher = sessions["shared-0"].watcher.as_ref().unwrap();
            assert!(sessions
                .values()
                .all(|session| { Arc::ptr_eq(watcher, session.watcher.as_ref().unwrap()) }));
            Arc::clone(watcher)
        };
        manager.start_with_emitter(
            &test_record("shared-0", root.path()),
            Arc::new(RecordingEmitter::default()),
            root.path().to_path_buf(),
        );
        assert!(Arc::ptr_eq(
            &watcher,
            manager.sessions.lock().unwrap()["shared-0"]
                .watcher
                .as_ref()
                .unwrap()
        ));
        let weak = Arc::downgrade(&watcher);
        drop(watcher);
        for index in 0..11 {
            manager.stop(&format!("shared-{index}"), RuntimeSessionStatus::Completed);
        }
        assert!(weak.upgrade().is_some());
        manager.stop("shared-11", RuntimeSessionStatus::Completed);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn shared_watcher_delivers_to_remaining_session_after_first_owner_stops() {
        let root = TempDir::new("activity-watcher-handoff");
        let manager = ActivityManager::new();
        let emitter = Arc::new(RecordingEmitter::default());
        for id in ["first", "remaining"] {
            manager.start_with_emitter(
                &test_record(id, root.path()),
                Arc::clone(&emitter) as Arc<dyn ActivityEmitter>,
                root.path().to_path_buf(),
            );
        }
        manager.stop("first", RuntimeSessionStatus::Completed);
        fs::write(root.path().join("handoff.ts"), "export const ready = true;").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let snapshot = manager.snapshot("remaining").unwrap();
            if snapshot.files.iter().any(|file| file.path == "handoff.ts") {
                assert_eq!(snapshot.attribution, ActivityAttribution::Reliable);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "remaining session lost its file watch"
            );
            thread::sleep(Duration::from_millis(20));
        }
        assert!(manager.snapshot("first").unwrap().files.is_empty());
        manager.stop("remaining", RuntimeSessionStatus::Completed);
    }

    #[test]
    fn shared_working_directory_withholds_file_attribution() {
        let root = TempDir::new("activity-shared-root");
        let manager = ActivityManager::new();
        let first_emitter = Arc::new(RecordingEmitter::default());
        let second_emitter = Arc::new(RecordingEmitter::default());
        manager.start_with_emitter(
            &test_record("shared-one", root.path()),
            Arc::clone(&first_emitter) as Arc<dyn ActivityEmitter>,
            root.path().to_path_buf(),
        );
        manager.start_with_emitter(
            &test_record("shared-two", root.path()),
            Arc::clone(&second_emitter) as Arc<dyn ActivityEmitter>,
            root.path().to_path_buf(),
        );

        let first_attribution = first_emitter.snapshots.lock().unwrap().last().cloned();
        let second_attribution = second_emitter.snapshots.lock().unwrap().last().cloned();
        assert_eq!(
            first_attribution.map(|snapshot| snapshot.attribution),
            Some(ActivityAttribution::Ambiguous)
        );
        assert_eq!(
            second_attribution.map(|snapshot| snapshot.attribution),
            Some(ActivityAttribution::Ambiguous)
        );

        fs::write(root.path().join("shared.ts"), "shared").unwrap();
        std::thread::sleep(Duration::from_millis(250));

        assert!(first_emitter
            .snapshots
            .lock()
            .unwrap()
            .iter()
            .all(|snapshot| snapshot.files.is_empty()));
        assert!(second_emitter
            .snapshots
            .lock()
            .unwrap()
            .iter()
            .all(|snapshot| snapshot.files.is_empty()));
    }

    #[test]
    fn stopping_a_working_session_keeps_its_final_attribution() {
        let root = TempDir::new("activity-stopped-root");
        let manager = ActivityManager::new();
        let emitter = Arc::new(RecordingEmitter::default());
        let record = test_record("stopped", root.path());
        manager.start_with_emitter(
            &record,
            Arc::clone(&emitter) as Arc<dyn ActivityEmitter>,
            root.path().to_path_buf(),
        );
        manager.observe_output("stopped", "Running npm test\n");

        manager.stop("stopped", RuntimeSessionStatus::Completed);

        let snapshot = emitter.snapshots.lock().unwrap().last().cloned().unwrap();
        assert_eq!(snapshot.attribution, ActivityAttribution::Reliable);
        assert_eq!(snapshot.attribution_notice, None);
        assert_eq!(snapshot.status, ActivityStatus::Completed);
        assert_eq!(
            snapshot.current_command_status,
            Some(ActivityCommandStatus::LastObserved)
        );
    }

    #[test]
    fn file_preview_is_bounded_and_scoped_to_a_known_session_file() {
        let root = TempDir::new("activity-preview");
        fs::write(root.path().join("tracked.ts"), "const answer = 42;\n").unwrap();
        fs::write(root.path().join("untracked.ts"), "should not be readable\n").unwrap();
        let manager = ActivityManager::new();
        let emitter = Arc::new(RecordingEmitter::default());
        manager.start_with_emitter(
            &test_record("preview", root.path()),
            Arc::clone(&emitter) as Arc<dyn ActivityEmitter>,
            root.path().to_path_buf(),
        );

        let mut event = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)));
        event.paths.push(PathBuf::from("tracked.ts"));
        manager.handle_notify("preview", Ok(event));

        let preview = manager.file_preview("preview", "tracked.ts").unwrap();
        assert_eq!(preview.path, "tracked.ts");
        assert_eq!(preview.content, "const answer = 42;\n");
        assert!(!preview.truncated);
        assert!(manager.file_preview("preview", "untracked.ts").is_none());
        assert!(manager.file_preview("preview", "../untracked.ts").is_none());
    }

    #[test]
    fn separate_rename_notifications_are_combined_into_one_file_entry() {
        let root = TempDir::new("activity-rename");
        let root_path = fs::canonicalize(root.path()).unwrap();
        let manager = ActivityManager::new();
        let emitter = Arc::new(RecordingEmitter::default());
        manager.start_with_emitter(
            &test_record("rename", root.path()),
            Arc::clone(&emitter) as Arc<dyn ActivityEmitter>,
            root.path().to_path_buf(),
        );

        let from = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::From)))
            .add_path(root_path.join("old.ts"));
        manager.handle_notify("rename", Ok(from));
        let to = Event::new(EventKind::Modify(ModifyKind::Name(RenameMode::To)))
            .add_path(root_path.join("new.ts"));
        manager.handle_notify("rename", Ok(to));

        let snapshot = manager.snapshot("rename").unwrap();
        assert_eq!(snapshot.files.len(), 1);
        assert_eq!(snapshot.files[0].operation, ActivityOperation::Rename);
        assert_eq!(snapshot.files[0].path, "new.ts");
        assert_eq!(snapshot.files[0].previous_path.as_deref(), Some("old.ts"));
    }

    #[test]
    fn command_output_extracts_named_bash_arguments() {
        assert_eq!(
            parse_output_command("⏺ Bash(command: \"uv run pytest\")"),
            Some(("uv run pytest".to_string(), ActivityCommandStatus::Running))
        );
        assert_eq!(
            parse_output_command("exec: cargo test --all"),
            Some((
                "cargo test --all".to_string(),
                ActivityCommandStatus::Running
            ))
        );
    }

    #[test]
    fn process_probe_prefers_the_launched_command_over_deeper_helpers() {
        let cargo = ProcessCommand {
            text: "cargo test".to_string(),
            score: 70,
            depth: 1,
            started_at: 10,
        };
        let rustc = ProcessCommand {
            text: "rustc --crate-name app".to_string(),
            score: 70,
            depth: 2,
            started_at: 11,
        };
        assert_eq!(
            pick_best_command(vec![rustc, cargo]).as_deref(),
            Some("cargo test")
        );
        assert_eq!(command_score("uv"), Some(70));
        assert_eq!(command_score("ruff"), Some(70));
        assert_eq!(command_score("weird-local-tool"), Some(40));
        assert_eq!(command_score("codex"), None);
        assert_eq!(command_score("less"), None);
    }

    #[test]
    fn live_task_prefers_the_running_command_over_a_recent_file() {
        let root = TempDir::new("activity-task-priority");
        let manager = ActivityManager::new();
        manager.start_with_emitter(
            &test_record("priority", root.path()),
            Arc::new(RecordingEmitter::default()),
            root.path().to_path_buf(),
        );

        let mut event = Event::new(EventKind::Modify(ModifyKind::Data(DataChange::Content)));
        event.paths.push(PathBuf::from("src/app.ts"));
        manager.handle_notify("priority", Ok(event));
        assert_eq!(
            manager
                .snapshot("priority")
                .unwrap()
                .current_task
                .as_deref(),
            Some("Editing src/app.ts")
        );

        {
            let mut sessions = manager.sessions.lock().unwrap();
            let session = sessions.get_mut("priority").unwrap();
            session.snapshot.current_command = Some("uv run pytest".into());
            session.snapshot.current_command_status = Some(ActivityCommandStatus::Running);
            refresh_current_task(session, now_millis());
        }
        assert_eq!(
            manager
                .snapshot("priority")
                .unwrap()
                .current_task
                .as_deref(),
            Some("Running uv run pytest")
        );
    }

    #[test]
    fn new_top_level_project_folders_are_watchable() {
        let root = TempDir::new("activity-new-folder");
        let apps = root.path().join("apps");
        fs::create_dir(&apps).unwrap();
        fs::create_dir(root.path().join("node_modules")).unwrap();
        assert!(should_watch_new_directory(root.path(), &apps));
        assert!(!should_watch_new_directory(
            root.path(),
            &root.path().join("node_modules")
        ));
        assert!(!should_watch_new_directory(root.path(), &apps.join("web")));
    }
}
