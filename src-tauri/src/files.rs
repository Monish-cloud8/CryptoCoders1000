//! Jailed project file access for the built-in editor.
//!
//! The renderer never sends a path FlagForge AI then trusts. It sends a project
//! id and a path *relative to that project*, and every one of them is rebuilt
//! here against the recorded project root, canonicalized, and proven to still
//! be inside it before a single byte is read or written. A symlink that points
//! out of the project resolves to somewhere outside the root, so it fails the
//! same containment check as `../../etc/passwd` does.
//!
//! Nothing in this module executes anything. It reads, writes, creates,
//! renames and removes files below one folder, and refuses everything else.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

/// Bytes of a single file the editor will load. Above this the editor is the
/// wrong tool and a truncated buffer that silently discards the tail on save
/// would be worse than refusing.
const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;

/// Entries returned for one directory. The tree loads a level at a time, so
/// this only has to bound a single pathological folder rather than a project.
const MAX_ENTRIES: usize = 5_000;

/// How much of a file is inspected for NUL before calling it binary.
const SNIFF_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryEntry {
    /// The final component, for display.
    pub name: String,
    /// Project-relative, forward-slashed. The only path form that crosses IPC.
    pub path: String,
    pub kind: EntryKind,
    /// None for directories, whose size means nothing here.
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectoryListing {
    /// Project-relative path of the folder itself. Empty string is the root.
    pub path: String,
    pub entries: Vec<DirectoryEntry>,
    /// True when `MAX_ENTRIES` cut the list, so the tree can say so instead of
    /// quietly showing a folder as smaller than it is.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: String,
    pub text: String,
    pub bytes: u64,
    /// Milliseconds. The editor sends this back on save so a file changed by an
    /// agent underneath the buffer is caught rather than overwritten.
    pub modified_at: Option<u64>,
    /// SHA-256 of the exact bytes opened, independent of filesystem timestamps.
    #[serde(default)]
    pub revision: String,
}

fn revision(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn conflict() -> String {
    "That file changed on disk since you opened it. Reopen it to see the new version before saving."
        .into()
}

/// Rejects path text that has no business being a project-relative path,
/// before it is ever joined to the root.
fn safe_relative(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(PathBuf::new());
    }
    if trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control()) {
        return Err("That file name contains characters FlagForge AI will not open.".to_string());
    }

    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err("Only paths inside the project can be opened.".to_string());
    }

    for part in path.components() {
        match part {
            Component::Normal(_) => {}
            Component::CurDir => {}
            // `..`, a drive letter, or a UNC share. None of them can appear in
            // a path that is supposed to stay inside one project.
            _ => {
                return Err("That path leaves the project folder.".to_string());
            }
        }
    }

    Ok(path.to_path_buf())
}

/// Renders a resolved path back into the project-relative, forward-slashed form
/// that is the only path shape the renderer ever sees.
fn relative_text(root: &Path, resolved: &Path) -> Result<String, String> {
    let relative = resolved
        .strip_prefix(root)
        .map_err(|_| "That path leaves the project folder.".to_string())?;
    let mut parts: Vec<String> = Vec::new();
    for part in relative.components() {
        match part {
            Component::Normal(text) => parts.push(text.to_string_lossy().to_string()),
            _ => return Err("That path leaves the project folder.".to_string()),
        }
    }
    Ok(parts.join("/"))
}

/// The project root, canonicalized once so every containment check below
/// compares two fully resolved paths.
pub fn root_of(project_path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(project_path)
        .map_err(|_| "That project folder can no longer be reached.".to_string())
}

/// Resolves an existing project-relative path and proves it stayed inside.
///
/// Canonicalization is what makes this hold against symlinks: a link inside the
/// project that points at `/etc` resolves to `/etc`, which does not start with
/// the root, so it is refused exactly like a `..` would have been.
pub fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let candidate = root.join(safe_relative(relative)?);
    let resolved = fs::canonicalize(&candidate)
        .map_err(|_| "That file no longer exists in this project.".to_string())?;
    if resolved != root && !resolved.starts_with(root) {
        return Err("That path leaves the project folder.".to_string());
    }
    Ok(resolved)
}

/// Resolves a path for something that does not exist yet.
///
/// The parent has to exist and be inside the project; the new name is then
/// appended to the *canonical* parent, so a symlinked parent cannot be used to
/// write outside the root.
fn resolve_new(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let requested = safe_relative(relative)?;
    let name = requested
        .file_name()
        .ok_or_else(|| "That name cannot be used for a file.".to_string())?
        .to_owned();
    let parent = requested.parent().unwrap_or(Path::new(""));

    let parent_text = parent.to_string_lossy().to_string();
    let resolved_parent = resolve(root, &parent_text)?;
    if !resolved_parent.is_dir() {
        return Err("That folder does not exist in this project.".to_string());
    }

    let target = resolved_parent.join(&name);
    if !target.starts_with(root) {
        return Err("That path leaves the project folder.".to_string());
    }
    Ok(target)
}

fn modified_millis(metadata: &fs::Metadata) -> Option<u64> {
    metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_millis() as u64)
}

pub fn list_directory(root: &Path, relative: &str) -> Result<DirectoryListing, String> {
    let resolved = resolve(root, relative)?;
    if !resolved.is_dir() {
        return Err("That path is not a folder.".to_string());
    }

    let reader = fs::read_dir(&resolved)
        .map_err(|_| "FlagForge AI does not have permission to read that folder.".to_string())?;

    let mut entries: Vec<DirectoryEntry> = Vec::new();
    let mut truncated = false;
    for item in reader {
        let Ok(item) = item else { continue };
        if entries.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        // `symlink_metadata` on purpose: a link is described as what it is here,
        // and only resolves — and is contained — when something opens it.
        let Ok(metadata) = item.metadata() else {
            continue;
        };
        let name = item.file_name().to_string_lossy().to_string();
        let path = match relative_text(root, &item.path()) {
            Ok(text) => text,
            // A name that cannot be expressed as a contained relative path is
            // skipped rather than shown as something the editor can open.
            Err(_) => continue,
        };
        let kind = if metadata.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        entries.push(DirectoryEntry {
            name,
            path,
            kind,
            size: if metadata.is_dir() {
                None
            } else {
                Some(metadata.len())
            },
        });
    }

    // Folders first, then case-insensitive by name, so the tree does not
    // reshuffle between platforms with different directory orders.
    entries.sort_by(|left, right| match (left.kind, right.kind) {
        (EntryKind::Directory, EntryKind::File) => std::cmp::Ordering::Less,
        (EntryKind::File, EntryKind::Directory) => std::cmp::Ordering::Greater,
        _ => left
            .name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
            .then_with(|| left.name.cmp(&right.name)),
    });

    Ok(DirectoryListing {
        path: relative_text(root, &resolved)?,
        entries,
        truncated,
    })
}

/// Directories a path picker has no business walking into: generated output,
/// vendored dependencies, and caches.
///
/// The list matters more than it looks. The walk is bounded by a visit budget,
/// and a budget spent inside a directory nobody wanted to mention is a picker
/// that answers "Nothing matches" for a file that is right there — a lie the
/// operator cannot see through. Four entries left `vendor`, `.venv`, `build`
/// and `.next` walked in full.
const SEARCH_SKIPPED: [&str; 16] = [
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "bower_components",
    "vendor",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".venv",
    "venv",
    "__pycache__",
    "Pods",
];

/// How many directory entries one search may look at before giving up.
///
/// The `@`-picker runs this on a keystroke, so the walk has to be bounded by
/// something that does not depend on the size of the repository. A search that
/// hits this ceiling returns what it found rather than failing: fewer
/// suggestions is a worse answer, a frozen keystroke is a broken one.
const MAX_SEARCH_VISITS: usize = 20_000;

/// Whether `query`'s characters appear in `candidate` in order.
///
/// Subsequence rather than substring because that is what a path picker is for:
/// `swrs` should find `src/swarm/records.ts` without the typist having to
/// remember which separators are in the way.
fn matches_query(candidate: &str, query: &str) -> bool {
    let mut haystack = candidate.chars();
    query
        .chars()
        .all(|wanted| haystack.any(|character| character == wanted))
}

/// Bounded fuzzy search over the project's paths, for the mission box's picker.
///
/// Returns project-relative, forward-slashed paths — the same shape as every
/// other path that crosses IPC, so what comes back can be handed straight to
/// [`read_file`] without being re-derived from anything absolute.
pub fn search_paths(root: &Path, query: &str, limit: usize) -> Result<Vec<String>, String> {
    let root = root_of(root)?;
    let needle = query.trim().to_lowercase();
    let mut found: Vec<String> = Vec::new();
    let mut visited = 0usize;
    // Breadth-first, so a deep generated tree that slipped past the skip list
    // cannot spend the whole visit budget before the top level is offered.
    let mut queue: std::collections::VecDeque<PathBuf> = std::collections::VecDeque::new();
    queue.push_back(root.clone());
    while let Some(directory) = queue.pop_front() {
        if found.len() >= limit || visited >= MAX_SEARCH_VISITS {
            break;
        }
        let Ok(reader) = fs::read_dir(&directory) else {
            continue;
        };
        for item in reader {
            if found.len() >= limit || visited >= MAX_SEARCH_VISITS {
                break;
            }
            visited += 1;
            let Ok(item) = item else { continue };
            let name = item.file_name().to_string_lossy().to_string();
            if SEARCH_SKIPPED.contains(&name.as_str()) {
                continue;
            }
            // `symlink_metadata`, so a link is never followed: a link pointing
            // out of the project would otherwise be walked as if it were part
            // of it, and could not be expressed as a contained relative path.
            let Ok(metadata) = fs::symlink_metadata(item.path()) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            let Ok(relative) = relative_text(&root, &item.path()) else {
                continue;
            };
            if metadata.is_dir() {
                queue.push_back(item.path());
            }
            if needle.is_empty() || matches_query(&relative.to_lowercase(), &needle) {
                found.push(relative);
            }
        }
    }
    Ok(found)
}

pub fn read_file(root: &Path, relative: &str) -> Result<FileContent, String> {
    let resolved = resolve(root, relative)?;
    let metadata = fs::metadata(&resolved)
        .map_err(|_| "That file no longer exists in this project.".to_string())?;
    if metadata.is_dir() {
        return Err("That path is a folder, not a file.".to_string());
    }
    if metadata.len() > MAX_READ_BYTES {
        return Err(format!(
            "That file is {} MB. The editor opens files up to 2 MB.",
            metadata.len() / (1024 * 1024)
        ));
    }

    let bytes = fs::read(&resolved)
        .map_err(|_| "FlagForge AI does not have permission to read that file.".to_string())?;
    if bytes.iter().take(SNIFF_BYTES).any(|byte| *byte == 0) {
        return Err("That looks like a binary file, so the editor will not open it.".to_string());
    }
    let revision = revision(&bytes);
    let text =
        String::from_utf8(bytes).map_err(|_| "That file is not valid UTF-8 text.".to_string())?;

    Ok(FileContent {
        path: relative_text(root, &resolved)?,
        bytes: metadata.len(),
        modified_at: modified_millis(&metadata),
        revision,
        text,
    })
}

/// Saves a file, refusing when it changed on disk since it was opened.
///
/// Agents write to the same checkout the editor is showing, so a blind write is
/// a real way to lose an agent's work. `expected_modified_at` is what the
/// buffer was loaded with; a mismatch stops the save and says so.
#[cfg(test)]
pub fn write_file(
    root: &Path,
    relative: &str,
    text: &str,
    expected_modified_at: Option<u64>,
) -> Result<FileContent, String> {
    write_file_revision(root, relative, text, expected_modified_at, None)
}

pub fn write_file_revision(
    root: &Path,
    relative: &str,
    text: &str,
    expected_modified_at: Option<u64>,
    expected_revision: Option<&str>,
) -> Result<FileContent, String> {
    write_checked(
        root,
        relative,
        text,
        expected_modified_at,
        expected_revision,
        || {},
    )
}

fn write_checked(
    root: &Path,
    relative: &str,
    text: &str,
    expected_modified_at: Option<u64>,
    expected_revision: Option<&str>,
    before_commit: impl FnOnce(),
) -> Result<FileContent, String> {
    // Serialize FlagForge AI writers; other processes need no cooperation for
    // hash checks, but can still race the final check/rename on ordinary FS APIs.
    static SAVES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SAVES.lock().map_err(|_| "File saves unavailable.")?;
    let resolved = resolve(root, relative)?;
    let metadata = fs::metadata(&resolved)
        .map_err(|_| "That file no longer exists in this project.".to_string())?;
    if metadata.is_dir() {
        return Err("That path is a folder, not a file.".to_string());
    }

    let opened = fs::read(&resolved).map_err(|_| "That file could not be read.")?;
    if let Some(expected) = expected_revision {
        if expected != revision(&opened) {
            return Err(conflict());
        }
    } else if let Some(expected) = expected_modified_at {
        if let Some(current) = modified_millis(&metadata) {
            if current != expected {
                return Err(
                    "That file changed on disk since you opened it. Reopen it to see the new \
                     version before saving."
                        .to_string(),
                );
            }
        }
    }

    let temporary = resolved.with_file_name(format!(".proofstack-save-{}", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut staged = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|_| "FlagForge AI does not have permission to write that file.".to_string())?;
        fs::set_permissions(&temporary, metadata.permissions())
            .map_err(|_| "Could not preserve file permissions.")?;
        staged
            .write_all(text.as_bytes())
            .map_err(|_| "That file could not be saved.")?;
        staged
            .sync_all()
            .map_err(|_| "That file could not be saved.")?;
        before_commit();
        if resolve(root, relative)? != resolved
            || fs::read(&resolved).map_err(|_| conflict())? != opened
        {
            return Err(conflict());
        }
        fs::rename(&temporary, &resolved)
            .map_err(|_| "That file could not be replaced.".to_string())
    })();
    let _ = fs::remove_file(&temporary);
    result?;

    let saved = fs::metadata(&resolved)
        .map_err(|_| "The file was written but could not be read back.".to_string())?;
    Ok(FileContent {
        path: relative_text(root, &resolved)?,
        text: text.to_string(),
        bytes: saved.len(),
        modified_at: modified_millis(&saved),
        revision: revision(text.as_bytes()),
    })
}

pub fn create_entry(root: &Path, relative: &str, kind: EntryKind) -> Result<String, String> {
    let target = resolve_new(root, relative)?;
    if target.exists() {
        return Err("Something with that name already exists here.".to_string());
    }
    match kind {
        EntryKind::Directory => {
            fs::create_dir(&target).map_err(|_| "That folder could not be created.".to_string())?
        }
        EntryKind::File => {
            fs::write(&target, "").map_err(|_| "That file could not be created.".to_string())?
        }
    }
    relative_text(root, &target)
}

/// Where the design tool parks files you attach to a prompt.
pub const ATTACHMENT_DIR: &str = ".proofstack/attachments";

/// Bytes a single attachment may be. An agent is being handed a path, not the
/// contents, but the file still lands in the user's repository.
const MAX_ATTACHMENT_BYTES: u64 = 64 * 1024 * 1024;

/// Copies a file the user picked into the project, and returns its
/// project-relative path.
///
/// The command authorizes the canonical source through a native grant first.
/// Open without following a replacement symlink and copy from that handle;
/// never reopen the renderer's path after the containment checks.
pub fn attach_file(root: &Path, source: &Path) -> Result<String, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let source_handle = options
        .open(source)
        .map_err(|_| "That file could not be read.".to_string())?;
    let metadata = source_handle
        .metadata()
        .map_err(|_| "That file could not be read.".to_string())?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err("Only a regular file can be attached.".to_string());
    }
    if metadata.len() > MAX_ATTACHMENT_BYTES {
        return Err("That file is larger than 64 MB.".to_string());
    }

    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty() && name != "." && name != "..")
        .ok_or_else(|| "That file has no name FlagForge AI can use.".to_string())?;
    let safe_name: String = name
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' => c,
            _ => '-',
        })
        .take(120)
        .collect();

    let folder = root.join(ATTACHMENT_DIR);
    fs::create_dir_all(&folder)
        .map_err(|_| "The attachments folder could not be created.".to_string())?;

    let canonical_folder = fs::canonicalize(&folder)
        .map_err(|_| "The attachments folder could not be resolved.".to_string())?;
    if !canonical_folder.starts_with(root) {
        return Err("That path leaves the project folder.".to_string());
    }
    // create_new also rejects dangling destination symlinks and concurrent
    // collisions. The name check alone would have followed them during copy.
    let mut destination = canonical_folder.join(&safe_name);
    let mut target = None;
    for attempt in 0..999 {
        destination = canonical_folder.join(if attempt == 0 {
            safe_name.clone()
        } else {
            format!("{attempt}-{safe_name}")
        });
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
        {
            Ok(file) => {
                target = Some(file);
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("That file could not be copied into the project.".into()),
        }
    }
    let mut target = target.ok_or_else(|| "Too many attachments share that name.".to_string())?;
    let result = (|| {
        target
            .set_permissions(metadata.permissions())
            .map_err(|_| "That file could not be copied into the project.")?;
        let count = std::io::copy(
            &mut source_handle.take(MAX_ATTACHMENT_BYTES + 1),
            &mut target,
        )
        .map_err(|_| "That file could not be copied into the project.")?;
        if count > MAX_ATTACHMENT_BYTES {
            return Err("That file is larger than 64 MB.");
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&destination);
        return Err(error.into());
    }
    relative_text(root, &destination)
}

pub fn rename_entry(root: &Path, from: &str, to: &str) -> Result<String, String> {
    let source = resolve(root, from)?;
    if source == root {
        return Err("The project folder itself cannot be renamed here.".to_string());
    }
    let target = resolve_new(root, to)?;
    if target.exists() {
        return Err("Something with that name already exists here.".to_string());
    }
    fs::rename(&source, &target).map_err(|_| "That file could not be renamed.".to_string())?;
    relative_text(root, &target)
}

/// Removes one file, or one directory that is already empty.
///
/// A recursive delete is deliberately not offered: this module exists to edit a
/// project, and "remove a folder and everything under it" is not something a
/// misread click in a file tree should be able to do.
pub fn delete_entry(root: &Path, relative: &str) -> Result<(), String> {
    let resolved = resolve(root, relative)?;
    if resolved == root {
        return Err("The project folder itself cannot be deleted.".to_string());
    }
    let metadata = fs::symlink_metadata(&resolved)
        .map_err(|_| "That file no longer exists in this project.".to_string())?;
    if metadata.is_dir() {
        let empty = fs::read_dir(&resolved)
            .map_err(|_| "That folder could not be read.".to_string())?
            .next()
            .is_none();
        if !empty {
            return Err("That folder is not empty. Delete what is inside it first.".to_string());
        }
        fs::remove_dir(&resolved).map_err(|_| "That folder could not be deleted.".to_string())
    } else {
        fs::remove_file(&resolved).map_err(|_| "That file could not be deleted.".to_string())
    }
}

#[cfg(test)]
mod tests;
