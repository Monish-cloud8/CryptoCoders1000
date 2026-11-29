//! Accurate, read-only Git status via libgit2.
//!
//! Only `Repository::open` and `Repository::statuses` are used. Nothing here
//! stages, commits, checks out, resets, fetches or writes to the repository,
//! and no `git` binary is ever spawned.

use crate::limits::ContextLimits;
use git2::{Delta, DiffFormat, DiffOptions, ErrorCode, Repository, Status, StatusOptions};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    /// One of: conflicted, staged, modified, deleted, untracked.
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitContext {
    pub is_repository: bool,
    pub current_branch: Option<String>,
    pub head_commit_short: Option<String>,
    pub has_uncommitted_changes: bool,
    pub staged_file_count: usize,
    pub modified_file_count: usize,
    pub untracked_file_count: usize,
    pub conflicted_file_count: usize,
    pub changed_files_preview: Vec<ChangedFile>,
    pub repository_warnings: Vec<String>,
}

/// The compact read-only Git view shown by Live Terminal Activity.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitActivitySummary {
    pub files_changed: usize,
    pub additions: usize,
    pub deletions: usize,
}

const MAX_DIFF_FILES: usize = 40;
const MAX_DIFF_FILE_BYTES: usize = 48 * 1024;
const MAX_DIFF_TOTAL_BYTES: usize = 160 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitDiffFile {
    pub path: String,
    pub status: String,
    pub binary: bool,
    pub patch: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitDiff {
    pub files: Vec<GitDiffFile>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitCommitSummary {
    pub short_id: String,
    pub summary: String,
    pub committed_at: u64,
}

const STAGED: Status = Status::INDEX_NEW
    .union(Status::INDEX_MODIFIED)
    .union(Status::INDEX_RENAMED)
    .union(Status::INDEX_TYPECHANGE);

const MODIFIED: Status = Status::WT_MODIFIED
    .union(Status::WT_RENAMED)
    .union(Status::WT_TYPECHANGE);

/// The label shown for a file, most severe first.
fn label(status: Status) -> Option<&'static str> {
    if status.is_conflicted() {
        Some("conflicted")
    } else if status.intersects(Status::INDEX_DELETED.union(Status::WT_DELETED)) {
        Some("deleted")
    } else if status.intersects(STAGED) {
        Some("staged")
    } else if status.intersects(MODIFIED) {
        Some("modified")
    } else if status.contains(Status::WT_NEW) {
        Some("untracked")
    } else {
        None
    }
}

fn head_details(repo: &Repository, context: &mut GitContext) {
    match repo.head() {
        Ok(head) => {
            context.head_commit_short = head
                .peel_to_commit()
                .ok()
                .map(|commit| commit.id().to_string()[..7].to_string());

            context.current_branch = if repo.head_detached().unwrap_or(false) {
                context
                    .head_commit_short
                    .as_ref()
                    .map(|short| format!("detached at {short}"))
                    .or_else(|| Some("detached HEAD".to_string()))
            } else {
                head.shorthand().map(|name| name.to_string())
            };
        }
        Err(error) if error.code() == ErrorCode::UnbornBranch => {
            // A fresh `git init`: HEAD points at a branch that has no commits.
            context.current_branch = repo
                .find_reference("HEAD")
                .ok()
                .and_then(|head| head.symbolic_target().map(|target| target.to_string()))
                .map(|target| {
                    target
                        .strip_prefix("refs/heads/")
                        .unwrap_or(&target)
                        .to_string()
                });
            context
                .repository_warnings
                .push("This repository has no commits yet.".to_string());
        }
        Err(_) => {
            context
                .repository_warnings
                .push("The current branch could not be read.".to_string());
        }
    }
}

/// Reads repository status. Never fails: an unreadable repository comes back as
/// warnings rather than an error, so planning still works.
pub fn inspect(root: &Path, limits: &ContextLimits) -> GitContext {
    let looks_like_repo = root.join(".git").exists();

    let repo = match Repository::open(root) {
        Ok(repo) => repo,
        Err(_) => {
            return GitContext {
                is_repository: looks_like_repo,
                repository_warnings: if looks_like_repo {
                    vec![
                        "This folder looks like a Git repository but it could not be opened."
                            .to_string(),
                    ]
                } else {
                    Vec::new()
                },
                ..GitContext::default()
            };
        }
    };

    let mut context = GitContext {
        is_repository: true,
        ..GitContext::default()
    };

    head_details(&repo, &mut context);

    let mut options = StatusOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(false)
        .include_ignored(false)
        .include_unmodified(false);

    let statuses = match repo.statuses(Some(&mut options)) {
        Ok(statuses) => statuses,
        Err(_) => {
            context
                .repository_warnings
                .push("Repository status could not be read.".to_string());
            return context;
        }
    };

    let mut total_changed = 0usize;
    for entry in statuses.iter() {
        let status = entry.status();
        let Some(label) = label(status) else { continue };

        if status.is_conflicted() {
            context.conflicted_file_count += 1;
        } else if status.intersects(STAGED.union(Status::INDEX_DELETED)) {
            context.staged_file_count += 1;
        } else if status.intersects(MODIFIED.union(Status::WT_DELETED)) {
            context.modified_file_count += 1;
        } else if status.contains(Status::WT_NEW) {
            context.untracked_file_count += 1;
        }

        total_changed += 1;
        if context.changed_files_preview.len() < limits.max_changed_files_preview {
            context.changed_files_preview.push(ChangedFile {
                path: entry.path().unwrap_or("<non-utf8 path>").to_string(),
                status: label.to_string(),
            });
        }
    }

    context.has_uncommitted_changes = total_changed > 0;

    if total_changed > context.changed_files_preview.len() {
        context.repository_warnings.push(format!(
            "Showing {} of {total_changed} changed files.",
            context.changed_files_preview.len()
        ));
    }

    context
}

/// Reads the current worktree/index change totals without invoking Git or
/// changing the repository. This is deliberately smaller than `inspect`: the
/// activity card needs totals, not a second full project context.
pub fn activity_summary(root: &Path) -> Option<GitActivitySummary> {
    let repo = Repository::open(root).ok()?;

    let mut status_options = StatusOptions::new();
    status_options
        .include_untracked(true)
        .recurse_untracked_dirs(false)
        .include_ignored(false)
        .include_unmodified(false);
    let files_changed = repo
        .statuses(Some(&mut status_options))
        .ok()
        .map(|statuses| {
            statuses
                .iter()
                .filter(|entry| label(entry.status()).is_some())
                .count()
        })
        .unwrap_or(0);

    let head_tree = repo
        .head()
        .ok()
        .and_then(|head| head.peel_to_commit().ok())
        .and_then(|commit| commit.tree().ok());
    let mut diff_options = DiffOptions::new();
    diff_options
        .include_untracked(true)
        .recurse_untracked_dirs(false)
        .show_untracked_content(false)
        .include_typechange(true)
        .ignore_submodules(true);
    let (additions, deletions) = repo
        .diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut diff_options))
        .ok()
        .and_then(|diff| diff.stats().ok())
        .map(|stats| (stats.insertions(), stats.deletions()))
        .unwrap_or((0, 0));

    Some(GitActivitySummary {
        files_changed,
        additions,
        deletions,
    })
}

fn diff_status(delta: Delta) -> &'static str {
    match delta {
        Delta::Added | Delta::Untracked => "added",
        Delta::Deleted => "deleted",
        Delta::Modified => "modified",
        Delta::Renamed => "renamed",
        Delta::Copied => "copied",
        Delta::Conflicted => "conflicted",
        Delta::Typechange => "changed",
        Delta::Unreadable => "unreadable",
        _ => "changed",
    }
}

fn diff_path(delta: &git2::DiffDelta<'_>) -> Option<String> {
    delta
        .new_file()
        .path()
        .or_else(|| delta.old_file().path())
        .map(|path| path.to_string_lossy().to_string())
        .filter(|path| !path.is_empty())
}

fn append_patch_line(patch: &mut String, line: git2::DiffLine<'_>) -> usize {
    let origin = match line.origin() {
        ' ' | '+' | '-' => line.origin(),
        '=' => '\\',
        '>' => '+',
        '<' => '-',
        _ => '\0',
    };
    if origin == '\0' {
        patch.push_str(&String::from_utf8_lossy(line.content()));
    } else {
        patch.push(origin);
        patch.push_str(&String::from_utf8_lossy(line.content()));
    }
    line.content().len() + usize::from(origin != '\0')
}

/// Returns a bounded diff between the current HEAD tree and the working tree.
/// This is read-only libgit2 inspection: it never stages, writes an index,
/// invokes hooks, or changes refs. Untracked directories are represented by
/// their bounded file entries only when libgit2 reports them directly.
pub fn diff(root: &Path) -> Result<GitDiff, String> {
    let repo =
        Repository::open(root).map_err(|_| "This folder is not a Git repository.".to_string())?;
    let head_tree = repo
        .head()
        .ok()
        .and_then(|head| head.peel_to_commit().ok())
        .and_then(|commit| commit.tree().ok());

    let mut options = DiffOptions::new();
    options
        .include_untracked(true)
        .recurse_untracked_dirs(false)
        .show_untracked_content(true)
        .include_typechange(true)
        .ignore_submodules(true);
    let changes = repo
        .diff_tree_to_workdir_with_index(head_tree.as_ref(), Some(&mut options))
        .map_err(|_| "Git could not read the project diff.".to_string())?;

    let mut result = GitDiff::default();
    let mut current: Option<GitDiffFile> = None;
    let mut total_bytes = 0usize;
    let mut stopped_at_total_limit = false;

    let printed = changes.print(DiffFormat::Patch, |delta, _hunk, line| {
        let Some(path) = diff_path(&delta) else {
            return true;
        };
        if current.as_ref().map(|file| file.path.as_str()) != Some(path.as_str()) {
            if let Some(file) = current.take() {
                result.files.push(file);
            }
            if result.files.len() >= MAX_DIFF_FILES {
                result.truncated = true;
                return false;
            }
            current = Some(GitDiffFile {
                path,
                status: diff_status(delta.status()).to_string(),
                binary: delta.new_file().is_binary() || delta.old_file().is_binary(),
                patch: String::new(),
                truncated: false,
            });
        }

        let Some(file) = current.as_mut() else {
            return true;
        };
        if file.binary || file.truncated {
            return true;
        }
        let line_bytes = line.content().len().saturating_add(1);
        if file.patch.len().saturating_add(line_bytes) > MAX_DIFF_FILE_BYTES {
            file.truncated = true;
            result.truncated = true;
            return true;
        }
        if total_bytes.saturating_add(line_bytes) > MAX_DIFF_TOTAL_BYTES {
            file.truncated = true;
            result.truncated = true;
            stopped_at_total_limit = true;
            return false;
        }
        total_bytes = total_bytes.saturating_add(append_patch_line(&mut file.patch, line));
        true
    });

    if printed.is_err() && !stopped_at_total_limit && !result.truncated {
        return Err("Git could not format the project diff.".to_string());
    }
    if let Some(file) = current {
        result.files.push(file);
    }
    Ok(result)
}

/// Returns a small, read-only recent-commit window without author emails or
/// repository paths. A missing/unborn HEAD is an empty history, not an error.
pub fn recent_commits(root: &Path, limit: usize) -> Result<Vec<GitCommitSummary>, String> {
    let repo =
        Repository::open(root).map_err(|_| "This folder is not a Git repository.".to_string())?;
    let mut walk = repo
        .revwalk()
        .map_err(|_| "Git history could not be read.".to_string())?;
    if walk.push_head().is_err() {
        return Ok(Vec::new());
    }

    Ok(walk
        .take(limit.min(20))
        .filter_map(Result::ok)
        .filter_map(|oid| repo.find_commit(oid).ok())
        .map(|commit| GitCommitSummary {
            short_id: commit.id().to_string()[..7].to_string(),
            summary: commit
                .summary()
                .unwrap_or("(no commit message)")
                .chars()
                .filter(|character| !character.is_control())
                .take(240)
                .collect(),
            committed_at: u64::try_from(commit.time().seconds()).unwrap_or(0),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use git2::{Repository, Signature};
    use std::fs;

    fn commit_all(repo: &Repository, message: &str) -> git2::Oid {
        let mut index = repo.index().unwrap();
        index
            .add_all(["*"], git2::IndexAddOption::DEFAULT, None)
            .unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let signature = Signature::now("FlagForge AI Test", "test@example.com").unwrap();
        let parents = repo
            .head()
            .ok()
            .and_then(|head| head.peel_to_commit().ok())
            .map(|commit| vec![commit])
            .unwrap_or_default();
        let parent_refs: Vec<&git2::Commit> = parents.iter().collect();
        repo.commit(
            Some("HEAD"),
            &signature,
            &signature,
            message,
            &tree,
            &parent_refs,
        )
        .unwrap()
    }

    #[test]
    fn a_plain_folder_is_not_a_repository() {
        let tmp = TempDir::new("git-plain");
        let context = inspect(tmp.path(), &ContextLimits::default());

        assert!(!context.is_repository);
        assert!(!context.has_uncommitted_changes);
        assert!(context.current_branch.is_none());
        assert!(context.repository_warnings.is_empty());
    }

    #[test]
    fn a_repository_with_no_commits_reports_an_unborn_branch() {
        let tmp = TempDir::new("git-unborn");
        Repository::init(tmp.path()).unwrap();

        let context = inspect(tmp.path(), &ContextLimits::default());

        assert!(context.is_repository);
        assert!(context.head_commit_short.is_none());
        assert!(context.current_branch.is_some());
        assert!(context
            .repository_warnings
            .iter()
            .any(|warning| warning.contains("no commits")));
    }

    #[test]
    fn counts_staged_modified_and_untracked_files() {
        let tmp = TempDir::new("git-status");
        let repo = Repository::init(tmp.path()).unwrap();
        fs::write(tmp.path().join("tracked.txt"), "one").unwrap();
        commit_all(&repo, "initial");

        fs::write(tmp.path().join("tracked.txt"), "two").unwrap();
        fs::write(tmp.path().join("fresh.txt"), "new").unwrap();
        fs::write(tmp.path().join("staged.txt"), "staged").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("staged.txt")).unwrap();
        index.write().unwrap();

        let context = inspect(tmp.path(), &ContextLimits::default());

        assert!(context.has_uncommitted_changes);
        assert_eq!(context.staged_file_count, 1);
        assert_eq!(context.modified_file_count, 1);
        assert_eq!(context.untracked_file_count, 1);
        assert_eq!(context.conflicted_file_count, 0);
        assert_eq!(context.head_commit_short.as_ref().map(|s| s.len()), Some(7));
        assert!(context
            .changed_files_preview
            .iter()
            .any(|file| file.path == "staged.txt" && file.status == "staged"));
    }

    #[test]
    fn a_clean_repository_reports_no_changes() {
        let tmp = TempDir::new("git-clean");
        let repo = Repository::init(tmp.path()).unwrap();
        fs::write(tmp.path().join("a.txt"), "one").unwrap();
        commit_all(&repo, "initial");

        let context = inspect(tmp.path(), &ContextLimits::default());

        assert!(!context.has_uncommitted_changes);
        assert!(context.changed_files_preview.is_empty());
        assert!(context.current_branch.is_some());
    }

    #[test]
    fn diff_is_read_only_and_includes_worktree_changes() {
        let tmp = TempDir::new("git-diff");
        let repo = Repository::init(tmp.path()).unwrap();
        fs::write(tmp.path().join("tracked.txt"), "one\n").unwrap();
        commit_all(&repo, "initial");

        fs::write(tmp.path().join("tracked.txt"), "two\n").unwrap();
        fs::write(tmp.path().join("fresh.txt"), "new\n").unwrap();

        let index_before = fs::read(repo.path().join("index")).unwrap();
        let result = diff(tmp.path()).unwrap();
        let index_after = fs::read(repo.path().join("index")).unwrap();

        assert_eq!(index_before, index_after);
        assert!(!result.truncated);
        assert!(result
            .files
            .iter()
            .any(|file| file.path == "tracked.txt" && file.patch.contains("+two")));
        assert!(result
            .files
            .iter()
            .any(|file| file.path == "fresh.txt" && file.patch.contains("+new")));
    }

    #[test]
    fn diff_rejects_a_plain_folder() {
        let tmp = TempDir::new("git-diff-plain");
        assert!(diff(tmp.path()).is_err());
    }

    #[test]
    fn activity_summary_reports_worktree_totals_without_writing_git() {
        let tmp = TempDir::new("git-activity-summary");
        let repo = Repository::init(tmp.path()).unwrap();
        fs::write(tmp.path().join("tracked.txt"), "one\n").unwrap();
        commit_all(&repo, "initial");

        fs::write(tmp.path().join("tracked.txt"), "one\ntwo\n").unwrap();
        fs::write(tmp.path().join("fresh.txt"), "new\n").unwrap();
        let before = fs::read(repo.path().join("index")).unwrap();
        let summary = activity_summary(tmp.path()).unwrap();
        let after = fs::read(repo.path().join("index")).unwrap();

        assert_eq!(before, after);
        assert_eq!(summary.files_changed, 2);
        assert!(summary.additions >= 1);
        assert_eq!(summary.deletions, 0);
    }

    #[test]
    fn activity_summary_is_none_for_plain_folders() {
        let tmp = TempDir::new("git-activity-plain");
        assert!(activity_summary(tmp.path()).is_none());
    }

    #[test]
    fn detached_head_is_reported_as_detached() {
        let tmp = TempDir::new("git-detached");
        let repo = Repository::init(tmp.path()).unwrap();
        fs::write(tmp.path().join("a.txt"), "one").unwrap();
        let oid = commit_all(&repo, "initial");
        repo.set_head_detached(oid).unwrap();

        let context = inspect(tmp.path(), &ContextLimits::default());

        assert!(context
            .current_branch
            .as_deref()
            .unwrap_or_default()
            .starts_with("detached"));
        assert!(context.head_commit_short.is_some());
    }

    #[test]
    fn a_damaged_repository_warns_instead_of_crashing() {
        let tmp = TempDir::new("git-damaged");
        fs::create_dir_all(tmp.path().join(".git")).unwrap();
        fs::write(tmp.path().join(".git").join("HEAD"), "not a ref").unwrap();

        let context = inspect(tmp.path(), &ContextLimits::default());

        assert!(context.is_repository);
        assert!(!context.repository_warnings.is_empty());
        assert!(!context.has_uncommitted_changes);
    }

    #[test]
    fn the_changed_files_preview_is_capped() {
        let tmp = TempDir::new("git-preview-cap");
        let repo = Repository::init(tmp.path()).unwrap();
        fs::write(tmp.path().join("seed.txt"), "seed").unwrap();
        commit_all(&repo, "initial");

        let limits = ContextLimits {
            max_changed_files_preview: 3,
            ..ContextLimits::default()
        };
        for i in 0..10 {
            fs::write(tmp.path().join(format!("new{i}.txt")), "x").unwrap();
        }

        let context = inspect(tmp.path(), &limits);

        assert_eq!(context.changed_files_preview.len(), 3);
        assert_eq!(context.untracked_file_count, 10);
        assert!(context
            .repository_warnings
            .iter()
            .any(|warning| warning.contains("Showing 3 of 10")));
    }
}
