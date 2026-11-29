//! ProofSwarm's Git isolation boundary.
//!
//! All paths, branches and argv are derived here from persisted identities.
//! There is deliberately no generic Git command entry point.

use crate::manager::{ManagerRole, ManagerTask, SwarmProposalRecord, SwarmProposalStatus};
use crate::store::{now_millis, unique_id};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
#[cfg(test)]
use std::process::Command;
use std::process::Output;

const MAX_SLUG: usize = 36;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WorktreeState {
    Active,
    Preserved,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeRecord {
    pub id: String,
    pub workspace_configuration_id: String,
    pub proposal_id: String,
    pub proposal_version: u32,
    pub task_id: String,
    pub path: String,
    pub branch: String,
    pub base_commit: String,
    pub head_commit: String,
    pub state: WorktreeState,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirtyCheckoutAcknowledgement {
    pub workspace_configuration_id: String,
    pub proposal_id: String,
    pub proposal_version: u32,
    pub base_commit: String,
    pub dirty_files: Vec<String>,
    pub acknowledged_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparationPreview {
    pub proposal_id: String,
    pub proposal_version: u32,
    pub base_commit: String,
    pub dirty_files: Vec<String>,
    pub requires_dirty_acknowledgement: bool,
    pub writable_task_ids: Vec<String>,
    pub read_only_task_ids: Vec<String>,
    pub already_prepared: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanWorktree {
    pub path: String,
    pub branch: Option<String>,
    pub head_commit: Option<String>,
}

fn valid_atom(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'))
}

fn safe_path_text(path: &Path) -> Result<(), String> {
    let text = path.to_string_lossy();
    if text.chars().any(char::is_control)
        || text.contains("\\\\")
        || text.as_bytes().get(1).is_some_and(|byte| *byte == b':')
    {
        return Err("That path is not safe for a ProofSwarm worktree.".to_string());
    }
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err("Worktree paths cannot traverse outside FlagForge AI's data folder.".to_string());
    }
    Ok(())
}

fn canonical(path: &Path, label: &str) -> Result<PathBuf, String> {
    safe_path_text(path)?;
    fs::canonicalize(path).map_err(|error| format!("Could not resolve {label}: {error}"))
}

pub fn contained(root: &Path, candidate: &Path) -> Result<PathBuf, String> {
    let root = canonical(root, "the ProofSwarm worktree folder")?;
    let candidate = canonical(candidate, "that worktree")?;
    if candidate == root || !candidate.starts_with(&root) {
        return Err("That worktree escapes FlagForge AI's managed folder.".to_string());
    }
    Ok(candidate)
}

pub(crate) fn run_git(repo: &Path, args: &[&str]) -> Result<Output, String> {
    safe_path_text(repo)?;
    crate::process::command("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .map_err(|error| format!("Could not run Git: {error}"))
}

pub(crate) fn git_ok(repo: &Path, args: &[&str], action: &str) -> Result<String, String> {
    let output = run_git(repo, args)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if detail.is_empty() {
            format!("Git could not {action}.")
        } else {
            format!("Git could not {action}: {detail}")
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub fn repository_root(project_path: &Path) -> Result<PathBuf, String> {
    let root = git_ok(
        project_path,
        &["rev-parse", "--show-toplevel"],
        "locate the repository root",
    )?;
    canonical(Path::new(&root), "the repository root")
}

pub fn head(repo: &Path) -> Result<String, String> {
    git_ok(repo, &["rev-parse", "HEAD"], "read HEAD")
}

pub fn current_branch(repo: &Path) -> Result<String, String> {
    git_ok(
        repo,
        &["rev-parse", "--abbrev-ref", "HEAD"],
        "read the current branch",
    )
}

pub fn changed_files(worktree: &Path, base_commit: &str) -> Result<Vec<String>, String> {
    let range = format!("{base_commit}..HEAD");
    let text = git_ok(
        worktree,
        &["diff", "--name-only", &range],
        "inspect changed files",
    )?;
    Ok(text
        .lines()
        .map(str::to_string)
        .filter(|line| !line.is_empty())
        .collect())
}

pub fn diff_text(worktree: &Path, base_commit: &str) -> Result<String, String> {
    let range = format!("{base_commit}..HEAD");
    let text = git_ok(
        worktree,
        &["diff", "--no-ext-diff", &range],
        "inspect the diff",
    )?;
    Ok(text.chars().take(128 * 1024).collect())
}

pub fn merge_branch(integration_worktree: &Path, branch: &str) -> Result<(), String> {
    if !branch.starts_with("ps/") || branch.chars().any(char::is_control) {
        return Err("Only a ProofSwarm-generated branch can enter integration.".to_string());
    }
    git_ok(
        integration_worktree,
        &["merge", "--no-ff", "--no-edit", branch],
        "merge the verified assignment into integration",
    )?;
    Ok(())
}

pub fn is_ancestor(repo: &Path, ancestor: &str, descendant: &str) -> Result<bool, String> {
    if ancestor.chars().any(char::is_control) || descendant.chars().any(char::is_control) {
        return Err("Git commit identities cannot contain control characters.".to_string());
    }
    Ok(
        run_git(repo, &["merge-base", "--is-ancestor", ancestor, descendant])?
            .status
            .success(),
    )
}

pub fn merge_integration_to_target(repo: &Path, integration_branch: &str) -> Result<(), String> {
    if !integration_branch.starts_with("ps/") {
        return Err("That is not a ProofSwarm integration branch.".to_string());
    }
    if !dirty_files(repo)?.is_empty() {
        return Err(
            "The primary checkout changed. ProofSwarm will not merge over local work.".to_string(),
        );
    }
    git_ok(
        repo,
        &["merge", "--ff-only", integration_branch],
        "fast-forward the explicitly approved target",
    )?;
    Ok(())
}

pub fn revert_integration(
    repo: &Path,
    pre_commit: &str,
    post_commit: &str,
) -> Result<String, String> {
    if head(repo)? != post_commit {
        return Err(
            "The target moved after integration. ProofSwarm generated no history rewrite."
                .to_string(),
        );
    }
    if !dirty_files(repo)?.is_empty() {
        return Err(
            "The primary checkout has local changes. Rollback was not attempted.".to_string(),
        );
    }
    let range = format!("{pre_commit}..{post_commit}");
    let commits = git_ok(
        repo,
        &["rev-list", "--first-parent", &range],
        "list the applied integration commits",
    )?;
    for commit in commits.lines().filter(|commit| !commit.is_empty()) {
        let parents = git_ok(
            repo,
            &["rev-list", "--parents", "-n", "1", commit],
            "inspect an integration commit",
        )?;
        if parents.split_whitespace().count() > 2 {
            git_ok(
                repo,
                &["revert", "-m", "1", "--no-edit", commit],
                "create a safe rollback commit",
            )?;
        } else {
            git_ok(
                repo,
                &["revert", "--no-edit", commit],
                "create a safe rollback commit",
            )?;
        }
    }
    head(repo)
}

pub fn dirty_files(repo: &Path) -> Result<Vec<String>, String> {
    let output = run_git(
        repo,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )?;
    if !output.status.success() {
        return Err("Git could not inspect the primary checkout.".to_string());
    }
    let mut files = Vec::new();
    for item in output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|item| !item.is_empty())
    {
        let text = String::from_utf8_lossy(item);
        let path = text.get(3..).unwrap_or_default().trim();
        if !path.is_empty() {
            files.push(path.chars().take(240).collect());
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

pub fn safe_slug(title: &str) -> String {
    let mut slug = String::new();
    let mut separator = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            if separator && !slug.is_empty() && slug.len() < MAX_SLUG {
                slug.push('-');
            }
            separator = false;
            if slug.len() < MAX_SLUG {
                slug.push(ch.to_ascii_lowercase());
            }
        } else {
            separator = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if slug.is_empty() {
        "task".to_string()
    } else {
        slug
    }
}

fn short_id(value: &str) -> String {
    let clean = value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    if clean.len() <= 10 {
        return clean;
    }
    format!("{}{}", &clean[..6], &clean[clean.len() - 4..])
}

pub fn branch_name(proposal: &SwarmProposalRecord, task: &ManagerTask) -> String {
    format!(
        "ps/{}/{}-{}",
        short_id(&proposal.workspace_configuration_id),
        short_id(&task.id),
        safe_slug(&task.title)
    )
}

pub fn task_is_writable(task: &ManagerTask) -> bool {
    task.role.writes_files()
        || (task.role == ManagerRole::Tester
            && (!task.allowed_scope.is_empty()
                || task
                    .expected_deliverables
                    .iter()
                    .any(|item| item.to_ascii_lowercase().contains("test"))))
}

fn validate_proposal(proposal: &SwarmProposalRecord) -> Result<(), String> {
    if proposal.status != SwarmProposalStatus::Approved {
        return Err("Workspaces require an approved ProofSwarm proposal.".to_string());
    }
    if !valid_atom(&proposal.workspace_configuration_id) || !valid_atom(&proposal.id) {
        return Err("That proposal has an invalid identity.".to_string());
    }
    Ok(())
}

pub fn preview(
    repo: &Path,
    proposal: &SwarmProposalRecord,
    existing: &[WorktreeRecord],
) -> Result<PreparationPreview, String> {
    validate_proposal(proposal)?;
    let base_commit = head(repo)?;
    let dirty_files = dirty_files(repo)?;
    let (writable, read_only): (Vec<&ManagerTask>, Vec<&ManagerTask>) = proposal
        .graph
        .tasks
        .iter()
        .partition(|task| task_is_writable(task));
    Ok(PreparationPreview {
        proposal_id: proposal.id.clone(),
        proposal_version: proposal.version,
        base_commit,
        requires_dirty_acknowledgement: !dirty_files.is_empty(),
        dirty_files,
        writable_task_ids: writable.into_iter().map(|task| task.id.clone()).collect(),
        read_only_task_ids: read_only.into_iter().map(|task| task.id.clone()).collect(),
        already_prepared: proposal
            .graph
            .tasks
            .iter()
            .filter(|task| task_is_writable(task))
            .all(|task| {
                existing.iter().any(|record| {
                    record.proposal_id == proposal.id
                        && record.task_id == task.id
                        && record.state == WorktreeState::Active
                })
            }),
    })
}

fn worktree_path(
    root: &Path,
    proposal: &SwarmProposalRecord,
    task: &ManagerTask,
) -> Result<PathBuf, String> {
    let workspace = short_id(&proposal.workspace_configuration_id);
    let task_id = short_id(&task.id);
    if !valid_atom(&workspace) || !valid_atom(&task_id) {
        return Err("That task cannot be used as a worktree identity.".to_string());
    }
    Ok(root.join(workspace).join(task_id))
}

fn rollback(repo: &Path, created: &[(PathBuf, String)]) {
    for (path, branch) in created.iter().rev() {
        let _ = run_git(repo, &["worktree", "remove", &path.to_string_lossy()]);
        let _ = run_git(repo, &["branch", "-d", branch]);
    }
}

pub fn prepare(
    repo: &Path,
    managed_root: &Path,
    proposal: &SwarmProposalRecord,
    acknowledgement: Option<&DirtyCheckoutAcknowledgement>,
    existing: &[WorktreeRecord],
) -> Result<Vec<WorktreeRecord>, String> {
    validate_proposal(proposal)?;
    fs::create_dir_all(managed_root)
        .map_err(|error| format!("Could not create the ProofSwarm worktree folder: {error}"))?;
    let managed_root = canonical(managed_root, "the ProofSwarm worktree folder")?;
    let preview = preview(repo, proposal, existing)?;
    if preview.requires_dirty_acknowledgement {
        let accepted = acknowledgement.is_some_and(|ack| {
            ack.workspace_configuration_id == proposal.workspace_configuration_id
                && ack.proposal_id == proposal.id
                && ack.proposal_version == proposal.version
                && ack.base_commit == preview.base_commit
        });
        if !accepted {
            return Err("The primary checkout has changes. Commit or stash them yourself, or explicitly proceed from the displayed HEAD.".to_string());
        }
    }

    let mut created: Vec<(PathBuf, String)> = Vec::new();
    let mut records = Vec::new();
    for task in proposal
        .graph
        .tasks
        .iter()
        .filter(|task| task_is_writable(task))
    {
        if existing.iter().any(|record| {
            record.proposal_id == proposal.id
                && record.task_id == task.id
                && record.state == WorktreeState::Active
        }) {
            continue;
        }
        let path = worktree_path(&managed_root, proposal, task)?;
        if path.exists() {
            rollback(repo, &created);
            return Err("A managed worktree path already exists without a live record. Inspect the orphan before preparing again.".to_string());
        }
        let parent = path
            .parent()
            .ok_or_else(|| "The worktree path has no parent.".to_string())?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create a worktree parent folder: {error}"))?;
        let parent = canonical(parent, "the worktree parent")?;
        if !parent.starts_with(&managed_root) {
            rollback(repo, &created);
            return Err("The worktree parent escapes FlagForge AI's managed folder.".to_string());
        }
        let branch = branch_name(proposal, task);
        let path_text = path.to_string_lossy().to_string();
        let result = git_ok(
            repo,
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                &path_text,
                &preview.base_commit,
            ],
            "create the isolated worktree",
        );
        if let Err(error) = result {
            rollback(repo, &created);
            return Err(error);
        }
        let resolved = match contained(&managed_root, &path) {
            Ok(path) => path,
            Err(error) => {
                created.push((path, branch));
                rollback(repo, &created);
                return Err(error);
            }
        };
        created.push((resolved.clone(), branch.clone()));
        records.push(WorktreeRecord {
            id: unique_id("wtr"),
            workspace_configuration_id: proposal.workspace_configuration_id.clone(),
            proposal_id: proposal.id.clone(),
            proposal_version: proposal.version,
            task_id: task.id.clone(),
            path: resolved.to_string_lossy().into_owned(),
            branch,
            base_commit: preview.base_commit.clone(),
            head_commit: head(&resolved)?,
            state: WorktreeState::Active,
            created_at: now_millis(),
        });
    }
    Ok(records)
}

pub fn prepare_integration(
    repo: &Path,
    managed_root: &Path,
    workspace_configuration_id: &str,
    swarm_id: &str,
    base_commit: &str,
) -> Result<WorktreeRecord, String> {
    if !valid_atom(workspace_configuration_id) || !valid_atom(swarm_id) {
        return Err("That integration identity is invalid.".to_string());
    }
    fs::create_dir_all(managed_root)
        .map_err(|error| format!("Could not create the ProofSwarm worktree folder: {error}"))?;
    let root = canonical(managed_root, "the ProofSwarm worktree folder")?;
    let parent = root.join(short_id(workspace_configuration_id));
    fs::create_dir_all(&parent)
        .map_err(|error| format!("Could not create the integration parent: {error}"))?;
    let parent = canonical(&parent, "the integration parent")?;
    if !parent.starts_with(&root) {
        return Err("The integration parent escapes FlagForge AI's managed folder.".to_string());
    }
    let path = parent.join(format!("integration-{}", short_id(swarm_id)));
    if path.exists() {
        return Err(
            "An integration worktree already exists. Inspect it before retrying.".to_string(),
        );
    }
    let branch = format!("ps/{}/integration", short_id(swarm_id));
    git_ok(
        repo,
        &[
            "worktree",
            "add",
            "-b",
            &branch,
            &path.to_string_lossy(),
            base_commit,
        ],
        "create the integration worktree",
    )?;
    let path = contained(&root, &path)?;
    Ok(WorktreeRecord {
        id: unique_id("wtr"),
        workspace_configuration_id: workspace_configuration_id.to_string(),
        proposal_id: swarm_id.to_string(),
        proposal_version: 0,
        task_id: "__integration__".to_string(),
        path: path.to_string_lossy().into_owned(),
        branch,
        base_commit: base_commit.to_string(),
        head_commit: head(&path)?,
        state: WorktreeState::Active,
        created_at: now_millis(),
    })
}

pub fn cleanup(
    repo: &Path,
    managed_root: &Path,
    record: &mut WorktreeRecord,
    confirm_unmerged: bool,
) -> Result<(), String> {
    if record.state == WorktreeState::Removed {
        return Err("That worktree was already removed.".to_string());
    }
    // Already gone from disk — a retry after a deletion that failed part-way
    // through, or a folder the operator removed themselves. There is nothing
    // to check and nothing to remove, and refusing here is what left a
    // half-deleted ProofSwarm impossible to finish deleting.
    if !Path::new(&record.path).exists() {
        record.state = WorktreeState::Removed;
        return Ok(());
    }
    let path = contained(managed_root, Path::new(&record.path))?;
    if !dirty_files(&path)?.is_empty() {
        return Err(
            "That worktree has uncommitted changes. ProofSwarm will not discard them.".to_string(),
        );
    }
    let branch_head = head(&path)?;
    let target_head = head(repo)?;
    let merged = run_git(
        repo,
        &["merge-base", "--is-ancestor", &branch_head, &target_head],
    )?
    .status
    .success();
    if !merged && !confirm_unmerged {
        return Err("That branch has unmerged work. Confirm this item to remove only its clean worktree; the branch will be preserved.".to_string());
    }
    git_ok(
        repo,
        &["worktree", "remove", &path.to_string_lossy()],
        "remove the clean worktree",
    )?;
    if merged {
        git_ok(
            repo,
            &["branch", "-d", &record.branch],
            "delete the merged branch",
        )?;
        record.state = WorktreeState::Removed;
    } else {
        record.state = WorktreeState::Preserved;
    }
    record.head_commit = branch_head;
    Ok(())
}

/// Performs every read-only safety check used by [`cleanup`] and returns the
/// canonical worktree path. Deleting a saved ProofSwarm calls this for every
/// active worktree before it removes the first one, so one dirty or malformed
/// record leaves both disk and persisted ownership untouched.
pub fn cleanup_preflight(
    repo: &Path,
    managed_root: &Path,
    record: &WorktreeRecord,
    confirm_unmerged: bool,
) -> Result<Option<PathBuf>, String> {
    if record.state != WorktreeState::Active {
        return Ok(None);
    }
    // A worktree that is no longer on disk has nothing left to check or remove.
    // Treating its absence as a hard error is what made a deletion that failed
    // part-way through permanently unretryable: the first worktree was gone,
    // so every later attempt refused at the preflight and the workspace could
    // never be deleted at all. The same is true of a folder the operator
    // removed by hand.
    if !Path::new(&record.path).exists() {
        return Ok(None);
    }
    let path = contained(managed_root, Path::new(&record.path))?;
    if !dirty_files(&path)?.is_empty() {
        return Err(
            "That worktree has uncommitted changes. ProofSwarm will not discard them.".to_string(),
        );
    }
    let branch_head = head(&path)?;
    let target_head = head(repo)?;
    let merged = run_git(
        repo,
        &["merge-base", "--is-ancestor", &branch_head, &target_head],
    )?
    .status
    .success();
    if !merged && !confirm_unmerged {
        return Err("That branch has unmerged work. Confirm this item to remove only its clean worktree; the branch will be preserved.".to_string());
    }
    Ok(Some(path))
}

pub fn scan_orphans(
    repo: &Path,
    managed_root: &Path,
    records: &[WorktreeRecord],
) -> Result<Vec<OrphanWorktree>, String> {
    if !managed_root.exists() {
        return Ok(Vec::new());
    }
    let managed_root = canonical(managed_root, "the ProofSwarm worktree folder")?;
    let known: BTreeSet<PathBuf> = records
        .iter()
        .filter(|record| record.state != WorktreeState::Removed)
        .filter_map(|record| fs::canonicalize(&record.path).ok())
        .collect();
    let listing = git_ok(repo, &["worktree", "list", "--porcelain"], "list worktrees")?;
    let mut result = Vec::new();
    let mut path: Option<PathBuf> = None;
    let mut head_commit = None;
    let mut branch = None;
    let mut flush = |path: &mut Option<PathBuf>,
                     head_commit: &mut Option<String>,
                     branch: &mut Option<String>| {
        if let Some(item) = path.take() {
            if item.starts_with(&managed_root) && !known.contains(&item) {
                result.push(OrphanWorktree {
                    path: item.to_string_lossy().into_owned(),
                    branch: branch.take(),
                    head_commit: head_commit.take(),
                });
            }
        }
        *head_commit = None;
        *branch = None;
    };
    for line in listing.lines().chain(std::iter::once("")) {
        if line.is_empty() {
            flush(&mut path, &mut head_commit, &mut branch);
        } else if let Some(value) = line.strip_prefix("worktree ") {
            path = fs::canonicalize(value).ok();
        } else if let Some(value) = line.strip_prefix("HEAD ") {
            head_commit = Some(value.to_string());
        } else if let Some(value) = line.strip_prefix("branch refs/heads/") {
            branch = Some(value.to_string());
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
