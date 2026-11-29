//! The FlagForge AI task engine: one prompt, one Git worktree, one branch.
//!
//! A stack task checks out `agent/<task-id>` at `.proofstack/wt/<task-id>`
//! inside the project's own repository, prepares the gitignored files the
//! config asks for, and hands the pane a directory the agent can break without
//! touching the primary checkout. Everything here follows the crate's Git
//! rules: argv is built from persisted identities, never from the renderer,
//! and the only forced operation is removing a worktree whose tracked and
//! untracked content has already been committed to a recorded snapshot.

use crate::verify::{self, VerificationStatus};
use crate::worktrees::{git_ok, repository_root, run_git};
use serde::{Deserialize, Serialize};
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};

/// Where task worktrees live, relative to the repository root. Inside the
/// repo — unlike ProofSwarm's app-data worktrees — because the plan for this
/// surface wants the checkouts visible beside the project, and a same-volume
/// path keeps `link` symlinks and future hardlink copies cheap.
const WORKTREE_DIR: &str = ".proofstack/wt";
/// The line kept in `.git/info/exclude` so task worktrees never show up as
/// untracked changes in the primary checkout. `info/exclude` rather than the
/// project's `.gitignore`: FlagForge AI must not dirty the user's tree.
const EXCLUDE_LINE: &str = "/.proofstack/";
const DEFAULT_PORT_RANGE: (u16, u16) = (4000, 4100);

#[cfg(unix)]
fn link_path(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(windows)]
fn link_path(target: &Path, at: &Path) -> std::io::Result<()> {
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, at)
    } else {
        std::os::windows::fs::symlink_file(target, at)
    }
}

/* --- proofstack.toml --- */

/// The parsed per-project config. A missing file is the default config, and an
/// unknown key is a warning, never an error: the file has to be safe to write
/// by hand.
#[derive(Debug, Clone, PartialEq)]
pub struct StackConfig {
    pub default_branch: Option<String>,
    /// Gitignored files copied from the primary checkout into a new worktree.
    pub copy: Vec<String>,
    /// Gitignored entries symlinked back to the primary checkout. Fast, but a
    /// package install run in one worktree is visible in all of them.
    pub link: Vec<String>,
    /// One command run once inside each new worktree, e.g. `pnpm install`.
    pub setup: Option<String>,
    pub port_range: (u16, u16),
    /// Ordered gate commands, consumed by the gate feature.
    pub gate: Vec<(String, String)>,
    pub gate_timeout_ms: u64,
}

impl Default for StackConfig {
    fn default() -> Self {
        Self {
            default_branch: None,
            copy: Vec::new(),
            link: Vec::new(),
            setup: None,
            port_range: DEFAULT_PORT_RANGE,
            gate: Vec::new(),
            gate_timeout_ms: verify::CHECK_TIMEOUT_MS,
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct RawConfig {
    #[serde(default)]
    project: RawProject,
    #[serde(default)]
    worktree: RawWorktree,
    /// A `toml::Table` so the checks run in the order the file declares them.
    #[serde(default)]
    gate: toml::Table,
}

#[derive(Debug, Default, Deserialize)]
struct RawProject {
    default_branch: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct RawWorktree {
    #[serde(default)]
    copy: Vec<String>,
    #[serde(default)]
    link: Vec<String>,
    setup: Option<String>,
    port_range: Option<Vec<u16>>,
}

/// A `copy`/`link` entry must stay inside the checkout it names.
fn safe_entry(entry: &str) -> bool {
    let path = Path::new(entry);
    !entry.is_empty()
        && !path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
        && !entry.chars().any(char::is_control)
}

/// Reads `proofstack.toml` from the repository root. Never fails: problems
/// come back as warnings beside whatever could still be understood.
pub fn load_config(repo_root: &Path) -> (StackConfig, Vec<String>) {
    let mut warnings = Vec::new();
    let file = repo_root.join("proofstack.toml");
    let text = match fs::read_to_string(&file) {
        Ok(text) => text,
        // Missing file = defaults. An unreadable file is worth a warning.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (StackConfig::default(), warnings);
        }
        Err(error) => {
            warnings.push(format!("proofstack.toml could not be read: {error}."));
            return (StackConfig::default(), warnings);
        }
    };

    let table: toml::Table = match text.parse() {
        Ok(table) => table,
        Err(error) => {
            warnings.push(format!("proofstack.toml could not be parsed: {error}."));
            return (StackConfig::default(), warnings);
        }
    };
    for key in table.keys() {
        // `agent` is reserved by the plan's schema; accepted silently until a
        // feature consumes it.
        if !matches!(key.as_str(), "project" | "worktree" | "gate" | "agent") {
            warnings.push(format!(
                "proofstack.toml: `[{key}]` is not recognized and was ignored."
            ));
        }
    }

    let raw: RawConfig = match toml::Value::Table(table).try_into() {
        Ok(raw) => raw,
        Err(error) => {
            warnings.push(format!("proofstack.toml could not be understood: {error}."));
            return (StackConfig::default(), warnings);
        }
    };

    let mut config = StackConfig {
        default_branch: raw.project.default_branch,
        setup: raw.worktree.setup,
        ..StackConfig::default()
    };
    let mut keep_safe = |list: Vec<String>, name: &str| {
        let mut kept = Vec::new();
        for entry in list {
            if safe_entry(&entry) {
                kept.push(entry);
            } else {
                warnings.push(format!(
                    "proofstack.toml: `{entry}` in `worktree.{name}` must be a relative path inside the project, so it was ignored."
                ));
            }
        }
        kept
    };
    config.copy = keep_safe(raw.worktree.copy, "copy");
    config.link = keep_safe(raw.worktree.link, "link");
    match raw.worktree.port_range.as_deref() {
        None => {}
        Some([low, high]) if low < high => config.port_range = (*low, *high),
        Some(_) => warnings.push(
            "proofstack.toml: `worktree.port_range` must be two ports, low then high.".to_string(),
        ),
    }
    for (name, value) in raw.gate {
        match (name.as_str(), value) {
            ("timeout_seconds", toml::Value::Integer(seconds)) if seconds > 0 => {
                config.gate_timeout_ms = (seconds as u64).saturating_mul(1000);
            }
            (_, toml::Value::String(command)) => config.gate.push((name, command)),
            _ => warnings.push(format!(
                "proofstack.toml: `gate.{name}` should be a command string, so it was ignored."
            )),
        }
    }
    (config, warnings)
}

/* --- the task record --- */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StackTaskStatus {
    Preparing,
    Running,
    Idle,
    Gated,
    Passed,
    Failed,
    Merged,
    Discarded,
}

/// One prompt's isolated attempt. The worktree path and branch are derived in
/// Rust from the task id and recorded here; nothing downstream re-derives them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackTaskRecord {
    pub id: String,
    pub project_id: String,
    pub workspace_configuration_id: String,
    pub terminal_configuration_id: String,
    pub prompt: String,
    pub runtime_id: String,
    pub worktree_path: String,
    pub branch: String,
    pub base_commit: String,
    pub port: Option<u16>,
    pub status: StackTaskStatus,
    pub created_at: u64,
    /// How long copy + link + setup took, measured because a slow prepare is a
    /// product failure, not a detail.
    pub prepared_ms: Option<u64>,
    pub setup_summary: Option<String>,
    /// Tail of the setup command's output, scrubbed the same way check
    /// evidence is.
    pub setup_evidence: Option<String>,
    /// The commit that preserved the worktree's content when it was discarded.
    /// Discard is undoable because this exists.
    pub snapshot_commit: Option<String>,
    /// The default branch's head after this attempt was accepted. Absent on a
    /// record written before accept existed.
    #[serde(default)]
    pub merge_commit: Option<String>,
    /// The last gate run. A verdict about `gate.commit`, not about whatever
    /// the worktree holds now — accept re-checks that they still match.
    #[serde(default)]
    pub gate: Option<StackGateResult>,
    /// Set when a failing or missing gate was accepted anyway: when, and what
    /// the gate said at that moment. The override the plan wants on record.
    #[serde(default)]
    pub gate_override: Option<String>,
    /// Set when this attempt is one candidate of a best-of-N race. All the
    /// race's candidates share one id; there is no separate race record.
    #[serde(default)]
    pub race_id: Option<String>,
    pub session_id: Option<String>,
}

pub fn branch_name(task_id: &str) -> String {
    format!("agent/{task_id}")
}

pub fn worktree_path(repo_root: &Path, task_id: &str) -> PathBuf {
    repo_root.join(WORKTREE_DIR).join(task_id)
}

/* --- repository preflight --- */

/// Finds the repository root and explains uncooperative repos in plain words.
pub fn repository(project_path: &Path) -> Result<PathBuf, String> {
    repository_root(project_path).map_err(|_| {
        "This project is not a Git repository, so FlagForge AI cannot isolate a task for it. Run `git init` and make one commit first.".to_string()
    })
}

/// Warnings worth surfacing before the first task, not errors.
pub fn repository_notes(repo_root: &Path) -> Vec<String> {
    let mut notes = Vec::new();
    if repo_root.join(".gitmodules").exists() {
        notes.push(
            "This repository uses submodules. Task worktrees start with submodule folders empty; add a `setup` command to proofstack.toml if the agents need them.".to_string(),
        );
    }
    notes
}

/// Keeps `.proofstack/` out of `git status` without touching the project's own
/// `.gitignore`.
pub fn ensure_excluded(repo_root: &Path) -> Result<(), String> {
    let git_dir = git_ok(
        repo_root,
        &["rev-parse", "--git-common-dir"],
        "find its bookkeeping folder",
    )?;
    let git_dir = if Path::new(&git_dir).is_absolute() {
        PathBuf::from(git_dir)
    } else {
        repo_root.join(git_dir)
    };
    let info = git_dir.join("info");
    fs::create_dir_all(&info)
        .map_err(|error| format!("Could not prepare the repository's exclude file: {error}"))?;
    let exclude = info.join("exclude");
    let current = fs::read_to_string(&exclude).unwrap_or_default();
    if current.lines().any(|line| line.trim() == EXCLUDE_LINE) {
        return Ok(());
    }
    let mut next = current;
    if !next.is_empty() && !next.ends_with('\n') {
        next.push('\n');
    }
    next.push_str(EXCLUDE_LINE);
    next.push('\n');
    fs::write(&exclude, next)
        .map_err(|error| format!("Could not update the repository's exclude file: {error}"))
}

/// The branch accepted work lands on: the configured default branch, or the
/// first of `main`/`master` that exists. `None` when neither exists — a task
/// can still start from HEAD, but accept needs a named target.
pub fn default_branch(repo_root: &Path, config: &StackConfig) -> Result<Option<String>, String> {
    if let Some(branch) = config.default_branch.as_deref() {
        if branch.chars().any(char::is_control) {
            return Err("The configured default branch name is not usable.".to_string());
        }
        return match run_git(
            repo_root,
            &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        ) {
            Ok(output) if output.status.success() => Ok(Some(branch.to_string())),
            _ => Err(format!(
                "proofstack.toml names `{branch}` as the default branch, but this repository has no such branch."
            )),
        };
    }
    for candidate in ["main", "master"] {
        if let Ok(commit) = run_git(
            repo_root,
            &["rev-parse", "--verify", &format!("refs/heads/{candidate}")],
        ) {
            if commit.status.success() {
                return Ok(Some(candidate.to_string()));
            }
        }
    }
    Ok(None)
}

/// The commit a new task starts from: the default branch's head, or wherever
/// HEAD is when no default branch exists.
pub fn resolve_base(repo_root: &Path, config: &StackConfig) -> Result<String, String> {
    if let Some(branch) = default_branch(repo_root, config)? {
        return git_ok(
            repo_root,
            &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
            "read the default branch",
        );
    }
    git_ok(repo_root, &["rev-parse", "HEAD"], "read HEAD").map_err(|_| {
        "This repository has no commits yet. Make one commit before starting a task.".to_string()
    })
}

/* --- create and prepare --- */

pub fn create_worktree(
    repo_root: &Path,
    task_id: &str,
    base_commit: &str,
) -> Result<PathBuf, String> {
    let path = worktree_path(repo_root, task_id);
    if path.exists() {
        return Err(
            "A worktree for this task already exists. Clean up leftovers first.".to_string(),
        );
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not prepare the worktree folder: {error}"))?;
    }
    let branch = branch_name(task_id);
    let path_text = path.to_string_lossy().into_owned();
    git_ok(
        repo_root,
        &["worktree", "add", &path_text, "-b", &branch, base_commit],
        "create the task's isolated checkout",
    )?;
    Ok(path)
}

fn copy_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    let kind = fs::symlink_metadata(from)?;
    if kind.is_dir() {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if kind.is_file() {
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(from, to)?;
    }
    // Symlinks inside a copied tree are skipped: copying one faithfully would
    // re-point the worktree at the primary checkout, which `link` does openly.
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrepareOutcome {
    pub warnings: Vec<String>,
    pub setup_summary: Option<String>,
    pub setup_evidence: Option<String>,
    pub setup_failed: bool,
}

/// Copies, links and runs setup inside a fresh worktree. Only a failed setup
/// command fails the prepare: a missing `.env` in the primary checkout is a
/// warning, because the config describes files the project might have.
pub fn prepare_worktree(repo_root: &Path, worktree: &Path, config: &StackConfig) -> PrepareOutcome {
    let mut outcome = PrepareOutcome::default();
    for entry in &config.copy {
        let from = repo_root.join(entry);
        if !from.exists() {
            outcome.warnings.push(format!(
                "`{entry}` is not in the primary checkout, so it was not copied."
            ));
            continue;
        }
        if let Err(error) = copy_recursive(&from, &worktree.join(entry)) {
            outcome
                .warnings
                .push(format!("`{entry}` could not be copied: {error}."));
        }
    }
    for entry in &config.link {
        let target = repo_root.join(entry);
        if !target.exists() {
            outcome.warnings.push(format!(
                "`{entry}` is not in the primary checkout, so it was not linked."
            ));
            continue;
        }
        let at = worktree.join(entry);
        let created = at
            .parent()
            .map(fs::create_dir_all)
            .unwrap_or(Ok(()))
            .and_then(|_| link_path(&target, &at));
        if let Err(error) = created {
            outcome
                .warnings
                .push(format!("`{entry}` could not be linked: {error}."));
        }
    }
    if let Some(command) = config.setup.as_deref() {
        let (status, message, evidence) =
            verify::run_check(worktree, command, config.gate_timeout_ms);
        outcome.setup_failed = status != VerificationStatus::Passed;
        outcome.setup_summary = Some(message);
        outcome.setup_evidence = if evidence.is_empty() {
            None
        } else {
            Some(evidence)
        };
    }
    outcome
}

/// The first free port in the configured range that no other live task holds.
pub fn allocate_port(range: (u16, u16), taken: &[u16]) -> Option<u16> {
    (range.0..=range.1)
        .find(|port| !taken.contains(port) && TcpListener::bind(("127.0.0.1", *port)).is_ok())
}

/* --- the diff: what the attempt really changed --- */

const MAX_DIFF_FILES: usize = 400;
const MAX_FILE_PATCH: usize = 200_000;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackDiffFile {
    pub path: String,
    /// `added` | `modified` | `deleted` | `changed` (mode/type churn).
    pub status: String,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
    /// The unified patch for this file, headers included. Empty for binaries.
    pub patch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackDiff {
    pub task_id: String,
    pub base_commit: String,
    pub files: Vec<StackDiffFile>,
    pub additions: u32,
    pub deletions: u32,
    /// True when the file list itself was capped, not just one patch.
    pub truncated: bool,
}

/// Git run inside the worktree against a throwaway index file, so the whole
/// tree — committed, staged, unstaged and untracked alike — can be compared to
/// the base without touching the agent's real index.
fn run_git_indexed(
    worktree: &Path,
    index: &Path,
    args: &[&str],
) -> Result<std::process::Output, String> {
    crate::process::command("git")
        .arg("-C")
        .arg(worktree)
        .env("GIT_INDEX_FILE", index)
        .args(args)
        .output()
        .map_err(|error| format!("Could not run Git: {error}"))
}

fn git_indexed_ok(
    worktree: &Path,
    index: &Path,
    args: &[&str],
    action: &str,
) -> Result<Vec<u8>, String> {
    let output = run_git_indexed(worktree, index, args)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("Git could not {action}.")
        } else {
            format!("Git could not {action}: {detail}")
        });
    }
    Ok(output.stdout)
}

fn status_word(letter: char) -> &'static str {
    match letter {
        'A' => "added",
        'M' => "modified",
        'D' => "deleted",
        _ => "changed",
    }
}

/// The attempt's whole truth against its base: every commit on the branch plus
/// whatever is sitting uncommitted or untracked in the worktree. Read-only —
/// the agent's index, tree and refs are untouched.
pub fn diff(record: &StackTaskRecord) -> Result<StackDiff, String> {
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    static DIFF_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let index = std::env::temp_dir().join(format!(
        "proofstack-diff-index-{}-{}",
        std::process::id(),
        DIFF_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_file(&index);
    let result = diff_with_index(record, &worktree, &index);
    let _ = fs::remove_file(&index);
    result
}

fn diff_with_index(
    record: &StackTaskRecord,
    worktree: &Path,
    index: &Path,
) -> Result<StackDiff, String> {
    // An empty temporary index plus `add -A` stages the tree as it really is,
    // untracked files included, `.gitignore` respected.
    git_indexed_ok(worktree, index, &["add", "-A", "."], "read the worktree")?;

    let base = record.base_commit.as_str();
    let statuses = git_indexed_ok(
        worktree,
        index,
        &["diff", "--cached", "--name-status", "-z", base],
        "compare the worktree to its base",
    )?;
    let numbers = git_indexed_ok(
        worktree,
        index,
        &["diff", "--cached", "--numstat", "-z", base],
        "count the changes",
    )?;
    let patches = git_indexed_ok(
        worktree,
        index,
        &["diff", "--cached", "--no-color", "--no-ext-diff", base],
        "read the changes",
    )?;

    // name-status -z: STATUS NUL path NUL …  (rename detection is off, so the
    // shape is always one status, one path).
    let mut order: Vec<(String, char)> = Vec::new();
    let mut parts = statuses.split(|byte| *byte == 0);
    while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
        if status.is_empty() {
            break;
        }
        let letter = *status.first().unwrap_or(&b'M') as char;
        order.push((String::from_utf8_lossy(path).into_owned(), letter));
    }

    // numstat -z: "added TAB deleted TAB path NUL"; binaries count as "-".
    let mut counts: std::collections::BTreeMap<String, (u32, u32, bool)> =
        std::collections::BTreeMap::new();
    for entry in numbers.split(|byte| *byte == 0) {
        let text = String::from_utf8_lossy(entry);
        let mut fields = text.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let binary = added == "-";
        counts.insert(
            path.to_string(),
            (
                added.parse().unwrap_or(0),
                deleted.parse().unwrap_or(0),
                binary,
            ),
        );
    }

    // The patch, split at file boundaries. Only header lines start with
    // "diff --git": content lines always carry a +, -, space or \ prefix.
    let patch_text = String::from_utf8_lossy(&patches);
    let mut patch_for: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    for block in patch_text
        .split_inclusive('\n')
        .fold(Vec::<String>::new(), |mut blocks, line| {
            if line.starts_with("diff --git ") || blocks.is_empty() {
                blocks.push(String::new());
            }
            if let Some(last) = blocks.last_mut() {
                last.push_str(line);
            }
            blocks
        })
    {
        // `diff --git a/<path> b/<path>` — the b-side names the file today.
        let Some(header) = block.lines().next() else {
            continue;
        };
        let Some(path) = header.split(" b/").nth(1) else {
            continue;
        };
        patch_for.insert(path.to_string(), block);
    }

    let mut files = Vec::new();
    let mut additions = 0u32;
    let mut deletions = 0u32;
    let truncated_list = order.len() > MAX_DIFF_FILES;
    for (path, letter) in order.into_iter().take(MAX_DIFF_FILES) {
        let (added, deleted, binary) = counts.get(&path).copied().unwrap_or((0, 0, false));
        additions += added;
        deletions += deleted;
        let full = if binary {
            String::new()
        } else {
            patch_for.remove(&path).unwrap_or_default()
        };
        let truncated = full.len() > MAX_FILE_PATCH;
        let patch = if truncated {
            let mut cut = full;
            cut.truncate(
                (0..=MAX_FILE_PATCH)
                    .rev()
                    .find(|index| cut.is_char_boundary(*index))
                    .unwrap_or(0),
            );
            cut
        } else {
            full
        };
        files.push(StackDiffFile {
            path,
            status: status_word(letter).to_string(),
            additions: added,
            deletions: deleted,
            binary,
            patch,
            truncated,
        });
    }

    Ok(StackDiff {
        task_id: record.id.clone(),
        base_commit: record.base_commit.clone(),
        files,
        additions,
        deletions,
        truncated: truncated_list,
    })
}

/* --- checkpoints: the attempt's linear history, and the way back --- */

/// How a checkpoint label is stamped into its commit subject, so the history
/// can be read straight out of `git log` with no second store to drift.
const CHECKPOINT_PREFIX: &str = "Checkpoint — ";
const CHECKPOINT_LABEL_CHARS: usize = 60;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackCheckpoint {
    pub commit: String,
    /// The commit subject: a FlagForge AI checkpoint label, an agent's own
    /// commit message, or "Where the task began" for the base.
    pub subject: String,
    /// Unix seconds.
    pub at: u64,
    pub is_head: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackHistory {
    /// Newest first, ending at the base commit.
    pub checkpoints: Vec<StackCheckpoint>,
    /// True when the worktree holds changes no checkpoint has yet.
    pub dirty: bool,
}

/// One line of prompt, stamped into a checkpoint subject.
pub fn checkpoint_label(prompt: &str) -> String {
    let first = prompt.trim().lines().next().unwrap_or("").trim();
    let mut label: String = first.chars().take(CHECKPOINT_LABEL_CHARS).collect();
    if label.len() < first.len() {
        label.push('…');
    }
    if label.is_empty() {
        label.push_str("untitled");
    }
    format!("{CHECKPOINT_PREFIX}{label}")
}

/// The attempt's history, derived from the branch itself: every commit between
/// the base and HEAD is a state the task can return to, whether FlagForge AI
/// stamped it or the agent committed it on its own.
pub fn history(record: &StackTaskRecord) -> Result<StackHistory, String> {
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    let range = format!("{}..HEAD", record.base_commit);
    let log = git_ok(
        &worktree,
        &["log", "--format=%H%x00%s%x00%ct", &range],
        "read the task's history",
    )?;
    let head = git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")?;
    let mut checkpoints = Vec::new();
    for line in log.lines() {
        let mut fields = line.split('\0');
        let (Some(commit), Some(subject), Some(at)) = (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        checkpoints.push(StackCheckpoint {
            commit: commit.to_string(),
            subject: subject.to_string(),
            at: at.parse().unwrap_or(0),
            is_head: commit == head,
        });
    }
    let base_at = git_ok(
        &worktree,
        &["show", "--no-patch", "--format=%ct", &record.base_commit],
        "read the base commit",
    )?;
    checkpoints.push(StackCheckpoint {
        commit: record.base_commit.clone(),
        subject: "Where the task began".to_string(),
        at: base_at.trim().parse().unwrap_or(0),
        is_head: head == record.base_commit,
    });
    let dirty = !git_ok(
        &worktree,
        &["status", "--porcelain"],
        "inspect the worktree",
    )?
    .is_empty();
    Ok(StackHistory { checkpoints, dirty })
}

/// Stamps the worktree's current state as a checkpoint. A clean worktree is
/// already a checkpoint (its HEAD), so nothing is written for it.
pub fn checkpoint(record: &StackTaskRecord, label: &str) -> Result<StackHistory, String> {
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    commit_all(&worktree, &checkpoint_label(label))?;
    history(record)
}

/// Returns the worktree to an earlier checkpoint, preserving where it was.
///
/// The current state — however broken — is committed first, so the rewind is
/// itself in the history and can be rewound. Then the branch moves with
/// `reset --hard`, the one place this crate resets anything: scoped to a task
/// worktree FlagForge AI created, aimed only at a commit already on this task's
/// branch, and running against a tree whose every file was just committed.
/// Gitignored files (the linked node_modules, the copied .env) are untouched.
pub fn rewind(
    repo_root: &Path,
    record: &StackTaskRecord,
    commit: &str,
) -> Result<StackHistory, String> {
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    // Only inside a checkout this module created.
    if !worktree.starts_with(repo_root.join(WORKTREE_DIR)) {
        return Err("That is not a task checkout, so it cannot be rewound.".to_string());
    }
    if commit.chars().any(char::is_control) || commit.is_empty() {
        return Err("That checkpoint name is not usable.".to_string());
    }
    commit_all(&worktree, &checkpoint_label("before this rewind"))?;
    // The target must be this task's own past: at or after the base, at or
    // before where the branch stands now.
    let head = git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")?;
    let on_branch = crate::worktrees::is_ancestor(&worktree, commit, &head)?
        && crate::worktrees::is_ancestor(&worktree, &record.base_commit, commit)?;
    if !on_branch {
        return Err(
            "That commit is not part of this task's history, so FlagForge AI will not rewind to it."
                .to_string(),
        );
    }
    git_ok(
        &worktree,
        &["reset", "--hard", commit],
        "return to the checkpoint",
    )?;
    history(record)
}

/* --- the gate: verified, not just finished --- */

/// How much of a check's output lives in the record and the UI. The file on
/// disk keeps everything; this is only the window the surface reads through.
const GATE_TAIL: usize = 4_000;
/// The rolling raw buffer the tail is computed from while streaming.
const GATE_TAIL_RAW: usize = 16_384;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackGateCheck {
    pub name: String,
    pub command: String,
    /// `running` | `passed` | `failed` | `refused`.
    pub status: String,
    /// One human line: "`pnpm test` failed with exit code 1."
    pub summary: String,
    pub duration_ms: u64,
    /// The scrubbed tail of the output. The full log is at `output_path`.
    pub output_tail: String,
    /// Full raw output on disk. Never truncated, whatever the UI shows.
    pub output_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackGateResult {
    pub task_id: String,
    /// The exact state this verdict is about. The gate checkpoints before it
    /// runs, so this is HEAD and the worktree was clean when checks started.
    pub commit: String,
    pub started_at: u64,
    pub finished_ms: Option<u64>,
    /// True only when every check passed.
    pub passed: bool,
    pub checks: Vec<StackGateCheck>,
}

fn scrubbed_tail(raw: &str) -> String {
    let (clean, _) = crate::conversation::scrub_secrets(&verify::strip_ansi(raw));
    let clean = clean.trim_end();
    if clean.len() <= GATE_TAIL {
        return clean.to_string();
    }
    let mut cut = clean.len() - GATE_TAIL;
    while cut < clean.len() && !clean.is_char_boundary(cut) {
        cut += 1;
    }
    format!("…{}", &clean[cut..])
}

/// Runs one gate command, streaming its growing output through `progress`.
/// Output goes to `log_path` in full; the returned check carries the tail.
fn run_gate_check(
    worktree: &Path,
    name: &str,
    command: &str,
    timeout_ms: u64,
    log_path: &Path,
    mut on_output: impl FnMut(&str),
) -> StackGateCheck {
    let mut check = StackGateCheck {
        name: name.to_string(),
        command: command.to_string(),
        status: "running".to_string(),
        summary: format!("`{command}` is running."),
        duration_ms: 0,
        output_tail: String::new(),
        output_path: log_path.to_string_lossy().into_owned(),
    };
    let Some(parts) = verify::runnable(command) else {
        check.status = "refused".to_string();
        check.summary =
            format!("`{command}` is not a plain command, so FlagForge AI refused to run it.");
        return check;
    };
    let started = std::time::Instant::now();
    let file = match fs::File::create(log_path) {
        Ok(file) => file,
        Err(error) => {
            check.status = "failed".to_string();
            check.summary = format!("The check's output could not be recorded: {error}.");
            return check;
        }
    };
    let errors = match file.try_clone() {
        Ok(errors) => errors,
        Err(error) => {
            check.status = "failed".to_string();
            check.summary = format!("The check's output could not be recorded: {error}.");
            return check;
        }
    };
    let spawned = crate::process::command(&parts[0])
        .args(&parts[1..])
        .current_dir(worktree)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::from(file))
        .stderr(std::process::Stdio::from(errors))
        .spawn();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            check.status = "failed".to_string();
            check.summary = format!("`{command}` could not be run here ({error}).");
            return check;
        }
    };

    // Stream by following the file the child writes: read what grew, keep a
    // bounded raw window, publish its scrubbed tail.
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let mut offset: u64 = 0;
    let mut raw_tail = String::new();
    let follow = |offset: &mut u64, raw_tail: &mut String| {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut reader) = fs::File::open(log_path) else {
            return false;
        };
        if reader.seek(SeekFrom::Start(*offset)).is_err() {
            return false;
        }
        let mut fresh = Vec::new();
        if reader.read_to_end(&mut fresh).is_err() || fresh.is_empty() {
            return false;
        }
        *offset += fresh.len() as u64;
        raw_tail.push_str(&String::from_utf8_lossy(&fresh));
        if raw_tail.len() > GATE_TAIL_RAW {
            let mut cut = raw_tail.len() - GATE_TAIL_RAW;
            while cut < raw_tail.len() && !raw_tail.is_char_boundary(cut) {
                cut += 1;
            }
            raw_tail.drain(..cut);
        }
        true
    };

    let exit = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                if follow(&mut offset, &mut raw_tail) {
                    check.output_tail = scrubbed_tail(&raw_tail);
                    check.duration_ms = started.elapsed().as_millis() as u64;
                    on_output(&check.output_tail);
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(_) => break None,
        }
    };
    follow(&mut offset, &mut raw_tail);
    check.output_tail = scrubbed_tail(&raw_tail);
    check.duration_ms = started.elapsed().as_millis() as u64;
    match exit {
        Some(status) if status.success() => {
            check.status = "passed".to_string();
            check.summary = format!("`{command}` passed.");
        }
        Some(status) => {
            check.status = "failed".to_string();
            check.summary = format!(
                "`{command}` failed{}.",
                status
                    .code()
                    .map(|code| format!(" with exit code {code}"))
                    .unwrap_or_default()
            );
        }
        None => {
            check.status = "failed".to_string();
            check.summary = format!(
                "`{command}` did not finish within the time FlagForge AI allows, so it was stopped."
            );
        }
    }
    check
}

/// Runs the whole gate inside the worktree. Checkpoints first, so the verdict
/// names an exact commit; runs every check rather than stopping at the first
/// failure, because "what else is broken" is part of the answer; and calls
/// `progress` with the growing result so a surface can stream it live.
pub fn run_gate(
    record: &StackTaskRecord,
    config: &StackConfig,
    log_root: &Path,
    progress: &dyn Fn(&StackGateResult),
) -> Result<StackGateResult, String> {
    if config.gate.is_empty() {
        return Err(
            "No gate is configured. Add [gate] commands to proofstack.toml to verify attempts before they land.".to_string(),
        );
    }
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    // The verdict is about a state, so pin the state first.
    checkpoint(record, "before the gate")?;
    let commit = git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")?;

    let started_at = crate::store::now_millis();
    let run_dir = log_root.join(&record.id).join(started_at.to_string());
    fs::create_dir_all(&run_dir)
        .map_err(|error| format!("Could not prepare a place for the gate's output: {error}"))?;

    let mut result = StackGateResult {
        task_id: record.id.clone(),
        commit,
        started_at,
        finished_ms: None,
        passed: false,
        checks: Vec::new(),
    };
    let opened = std::time::Instant::now();
    for (name, command) in &config.gate {
        let log_path = run_dir.join(format!("{}.log", safe_file_name(name)));
        result.checks.push(StackGateCheck {
            name: name.clone(),
            command: command.clone(),
            status: "running".to_string(),
            summary: format!("`{command}` is running."),
            duration_ms: 0,
            output_tail: String::new(),
            output_path: log_path.to_string_lossy().into_owned(),
        });
        progress(&result);
        let index = result.checks.len() - 1;
        let check = {
            // Borrow dance: the streaming callback updates this check in a
            // clone and publishes the whole result.
            let mut streaming = result.clone();
            let done = run_gate_check(
                &worktree,
                name,
                command,
                config.gate_timeout_ms,
                &log_path,
                |tail| {
                    if let Some(live) = streaming.checks.get_mut(index) {
                        live.output_tail = tail.to_string();
                        progress(&streaming);
                    }
                },
            );
            done
        };
        result.checks[index] = check;
        progress(&result);
    }
    result.passed = result.checks.iter().all(|check| check.status == "passed");
    result.finished_ms = Some(opened.elapsed().as_millis() as u64);
    progress(&result);
    Ok(result)
}

fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "check".to_string()
    } else {
        cleaned
    }
}

/* --- the merge queue: each diff passed alone, do they pass together --- */

/// Replays the attempt on top of where the default branch stands now.
///
/// Uncommitted work is committed first, so a rebase can never eat it. A
/// conflict aborts cleanly and says so in plain language: the attempt is left
/// exactly where it was, for a person to resolve or rewind.
///
/// The record's base moves to the target, because that is what the attempt is
/// a change *against* now — everything downstream (diff, gate, accept)
/// measures from it. The caller persists the record; this only decides.
pub fn rebase_onto(record: &mut StackTaskRecord, target_commit: &str) -> Result<String, String> {
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    if target_commit.chars().any(char::is_control) || target_commit.is_empty() {
        return Err("That commit name is not usable.".to_string());
    }
    commit_all(&worktree, "FlagForge AI: work in progress before rebase")?;
    let head = git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")?;
    // Already on top of it: nothing to replay, but the base still moves.
    if crate::worktrees::is_ancestor(&worktree, target_commit, &head)? {
        record.base_commit = target_commit.to_string();
        return Ok(head);
    }
    if let Err(error) = git_ok(
        &worktree,
        &["rebase", target_commit],
        "replay the attempt on the default branch",
    ) {
        // Leave no half-rebase behind.
        let _ = run_git(&worktree, &["rebase", "--abort"]);
        return Err(format!(
            "{error} This attempt conflicts with what is already on the default branch. Resolve it in the worktree, rewind to a checkpoint, or discard the attempt."
        ));
    }
    record.base_commit = target_commit.to_string();
    git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")
}

/* --- accept: land the attempt on the default branch --- */

/// Commits everything in the worktree, tracked and untracked, if anything is
/// dirty. Returns whether a commit was made.
fn commit_all(worktree: &Path, message: &str) -> Result<bool, String> {
    let dirty = !git_ok(worktree, &["status", "--porcelain"], "inspect the worktree")?.is_empty();
    if !dirty {
        return Ok(false);
    }
    git_ok(worktree, &["add", "-A"], "preserve the worktree's files")?;
    git_ok(
        worktree,
        &[
            "-c",
            "user.name=ProofStack",
            "-c",
            "user.email=proofstack@local",
            "commit",
            "-m",
            message,
        ],
        "preserve the worktree's files",
    )?;
    Ok(true)
}

/// Lands the attempt on the default branch and removes its worktree and
/// branch. Returns the default branch's new head.
///
/// Uncommitted work is committed to the agent branch first, so the merge is
/// the whole truth of the diff the user just read. When the user's checkout is
/// on the default branch, an ordinary merge runs there (fast-forward or merge
/// commit, git's choice); when it is anywhere else, the default branch ref is
/// fast-forwarded without touching their checkout, and a merge that cannot
/// fast-forward asks them to check the branch out rather than guessing.
pub fn accept(
    repo_root: &Path,
    record: &StackTaskRecord,
    default_branch: &str,
    // True when proofstack.toml configures a [gate]. With one configured,
    // nothing lands without a green verdict for the exact state being landed
    // — or the explicit override below.
    gate_required: bool,
    accept_override: bool,
) -> Result<String, String> {
    let worktree = PathBuf::from(&record.worktree_path);
    if !worktree.is_dir() {
        return Err("This task's checkout is no longer on disk.".to_string());
    }
    commit_all(&worktree, "FlagForge AI: accepted work")?;
    let mut head = git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")?;
    if head == record.base_commit {
        return Err(
            "This attempt has not changed anything yet, so there is nothing to accept.".to_string(),
        );
    }
    if gate_required && !accept_override {
        match &record.gate {
            Some(gate) if gate.passed && gate.commit == head => {}
            Some(gate) if gate.passed => {
                return Err(
                    "The gate passed, but the attempt has changed since that run. Run the gate again, or accept anyway.".to_string(),
                );
            }
            Some(_) => {
                return Err(
                    "The gate failed. Re-run it, rewind to a checkpoint, or accept anyway."
                        .to_string(),
                );
            }
            None => {
                return Err(
                    "This attempt has not been through the gate. Run the gate first, or accept anyway.".to_string(),
                );
            }
        }
    }
    if gate_required && accept_override {
        // The override rides in the history itself, not only in the record —
        // an empty marker commit, so it exists even when the tree was clean.
        git_ok(
            &worktree,
            &[
                "-c",
                "user.name=ProofStack",
                "-c",
                "user.email=proofstack@local",
                "commit",
                "--allow-empty",
                "-m",
                "FlagForge AI: accepted with the gate overridden",
            ],
            "record the override",
        )?;
        head = git_ok(&worktree, &["rev-parse", "HEAD"], "read the attempt")?;
    }

    let checked_out = crate::worktrees::current_branch(repo_root)?;
    if checked_out == default_branch {
        if let Err(error) = git_ok(
            repo_root,
            &["merge", "--no-edit", &record.branch],
            "merge the attempt",
        ) {
            // Leave no half-merge behind.
            let _ = run_git(repo_root, &["merge", "--abort"]);
            return Err(format!(
                "{error} The attempt does not merge cleanly into `{default_branch}`. Keep working, or resolve the conflict yourself."
            ));
        }
    } else if git_ok(
        repo_root,
        &["fetch", ".", &format!("{}:{default_branch}", record.branch)],
        "fast-forward the default branch",
    )
    .is_err()
    {
        return Err(format!(
            "`{default_branch}` is not checked out and has moved since this task started, so it cannot be fast-forwarded. Check out `{default_branch}` and accept again."
        ));
    }

    let merged = git_ok(
        repo_root,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/heads/{default_branch}"),
        ],
        "read the default branch",
    )?;
    // Forced only against gitignored leftovers: everything else was committed
    // above and now lives on the default branch.
    git_ok(
        repo_root,
        &["worktree", "remove", "--force", &record.worktree_path],
        "remove the task's checkout",
    )?;
    // `branch -d` proves merged-into-HEAD, but the user may be on any branch;
    // what matters is merged-into-default, which was just done above. Prove it
    // and then delete without asking HEAD's opinion.
    if !crate::worktrees::is_ancestor(repo_root, &head, &merged)? {
        return Err(
            "The merge did not land where it should have; the branch was kept.".to_string(),
        );
    }
    git_ok(
        repo_root,
        &["branch", "-D", &record.branch],
        "remove the task's branch",
    )?;
    Ok(merged)
}

/* --- discard, restore, reconcile --- */

/// Removes a task's worktree and branch, preserving its content first.
///
/// Everything tracked or untracked is committed to the agent branch before
/// anything is removed, and that commit's id is returned for the record. The
/// forced `worktree remove` after that snapshot can only destroy gitignored
/// build artifacts — which is exactly what discarding an attempt means. The
/// forced branch delete is safe for the same reason: the snapshot commit is
/// recorded, so the content stays reachable.
pub fn discard(repo_root: &Path, record: &StackTaskRecord) -> Result<Option<String>, String> {
    let path = PathBuf::from(&record.worktree_path);
    let mut snapshot = record.snapshot_commit.clone();
    if path.is_dir() {
        commit_all(&path, "FlagForge AI: snapshot before discard")?;
        snapshot = Some(git_ok(
            &path,
            &["rev-parse", "HEAD"],
            "record the snapshot",
        )?);
        git_ok(
            repo_root,
            &["worktree", "remove", "--force", &record.worktree_path],
            "remove the task's checkout",
        )?;
    } else {
        // The folder is already gone; make sure Git's bookkeeping agrees.
        let _ = run_git(repo_root, &["worktree", "prune"]);
    }
    if branch_exists(repo_root, &record.branch) {
        if snapshot.is_none() {
            snapshot = run_git(repo_root, &["rev-parse", &record.branch])
                .ok()
                .filter(|output| output.status.success())
                .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string());
        }
        git_ok(
            repo_root,
            &["branch", "-D", &record.branch],
            "remove the task's branch",
        )?;
    }
    Ok(snapshot)
}

fn branch_exists(repo_root: &Path, branch: &str) -> bool {
    run_git(
        repo_root,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .map(|output| output.status.success())
    .unwrap_or(false)
}

/// Undoes a discard: the branch comes back at the snapshot, in a fresh
/// worktree at the same path. Copy/link/setup run again afterwards, because
/// the snapshot deliberately holds no gitignored files.
pub fn restore(repo_root: &Path, record: &StackTaskRecord) -> Result<(), String> {
    let start = record
        .snapshot_commit
        .as_deref()
        .unwrap_or(&record.base_commit);
    let path = PathBuf::from(&record.worktree_path);
    if path.exists() {
        return Err("Something already exists where this task's checkout was.".to_string());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not prepare the worktree folder: {error}"))?;
    }
    git_ok(
        repo_root,
        &[
            "worktree",
            "add",
            &record.worktree_path,
            "-b",
            &record.branch,
            start,
        ],
        "restore the task's checkout",
    )?;
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StackReconcile {
    /// Folders under `.proofstack/wt` no live task record claims.
    pub orphan_worktrees: Vec<String>,
    /// `agent/*` branches no live task record claims.
    pub orphan_branches: Vec<String>,
}

/// Read-only: reports leftovers, removes nothing.
pub fn scan(repo_root: &Path, records: &[StackTaskRecord]) -> StackReconcile {
    let live: Vec<&StackTaskRecord> = records
        .iter()
        .filter(|record| record.status != StackTaskStatus::Discarded)
        .collect();
    let mut reconcile = StackReconcile::default();

    let root = repo_root.join(WORKTREE_DIR);
    if let Ok(entries) = fs::read_dir(&root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            let known = live
                .iter()
                .any(|record| Path::new(&record.worktree_path) == path);
            if !known {
                reconcile
                    .orphan_worktrees
                    .push(path.to_string_lossy().into_owned());
            }
        }
    }

    if let Ok(output) = run_git(
        repo_root,
        &[
            "for-each-ref",
            "refs/heads/agent/",
            "--format=%(refname:short)",
        ],
    ) {
        if output.status.success() {
            for branch in String::from_utf8_lossy(&output.stdout).lines() {
                let branch = branch.trim();
                if branch.is_empty() {
                    continue;
                }
                let known = live.iter().any(|record| record.branch == branch);
                if !known {
                    reconcile.orphan_branches.push(branch.to_string());
                }
            }
        }
    }
    reconcile.orphan_worktrees.sort();
    reconcile.orphan_branches.sort();
    reconcile
}

/// Removes what `scan` reported. Worktree folders are forced out — a crashed
/// task's checkout has no record left to snapshot into, and its branch (kept
/// by Git even when the folder dies) holds whatever was committed. Branches
/// are deleted with their tips still in the reflog.
pub fn cleanup_orphans(repo_root: &Path, reconcile: &StackReconcile) -> Vec<String> {
    let mut warnings = Vec::new();
    let root = repo_root.join(WORKTREE_DIR);
    for path in &reconcile.orphan_worktrees {
        // Only ever under `.proofstack/wt`, however the caller built the list.
        if !Path::new(path).starts_with(&root) {
            warnings.push(format!(
                "`{path}` is not a task worktree, so it was left alone."
            ));
            continue;
        }
        if let Err(error) = git_ok(
            repo_root,
            &["worktree", "remove", "--force", path],
            "remove a leftover checkout",
        ) {
            // Git may no longer know the folder at all; then it is just a dir.
            if let Err(remove_error) = fs::remove_dir_all(path) {
                warnings.push(format!("{error} ({remove_error})"));
            }
        }
    }
    let _ = run_git(repo_root, &["worktree", "prune"]);
    for branch in &reconcile.orphan_branches {
        if !branch.starts_with("agent/") || branch.chars().any(char::is_control) {
            continue;
        }
        if let Err(error) = git_ok(
            repo_root,
            &["branch", "-D", branch],
            "remove a leftover branch",
        ) {
            warnings.push(error);
        }
    }
    warnings
}

#[cfg(test)]
mod tests;
