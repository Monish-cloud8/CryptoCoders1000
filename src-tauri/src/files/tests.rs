//! Real-filesystem tests for the editor's jail.
//!
//! These use actual temporary directories and actual symlinks, because the
//! containment rules are about what the operating system resolves a path to,
//! and a mocked filesystem would only prove the mock agrees with itself.

use super::*;
use crate::testutil::TempDir;

#[test]
fn content_revision_catches_newer_backdated_and_equal_timestamp_changes() {
    use std::time::{Duration, UNIX_EPOCH};
    for seconds in [1, 100, 200] {
        let (_dir, root) = project("revision");
        let path = root.join("file.txt");
        fs::write(&path, "original").unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_times(fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(100)))
            .unwrap();
        let opened = read_file(&root, "file.txt").unwrap();
        fs::write(&path, "external edit").unwrap();
        file.set_times(
            fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds)),
        )
        .unwrap();
        assert!(write_file_revision(
            &root,
            "file.txt",
            "editor edit",
            opened.modified_at,
            Some(&opened.revision)
        )
        .unwrap_err()
        .contains("changed on disk"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "external edit");
    }
}

#[test]
fn unchanged_revision_saves_and_change_during_staging_is_preserved() {
    let (_dir, root) = project("revision-staging");
    let path = root.join("file.txt");
    fs::write(&path, "original").unwrap();
    let opened = read_file(&root, "file.txt").unwrap();
    let saved = write_file_revision(
        &root,
        "file.txt",
        "saved",
        opened.modified_at,
        Some(&opened.revision),
    )
    .unwrap();
    assert_eq!(saved.revision, revision(b"saved"));
    assert!(write_checked(
        &root,
        "file.txt",
        "editor edit",
        saved.modified_at,
        Some(&saved.revision),
        || fs::write(&path, "external during staging").unwrap()
    )
    .is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "external during staging");
    assert!(!fs::read_dir(&root).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".proofstack-save-")));
}

fn project(label: &str) -> (TempDir, PathBuf) {
    let dir = TempDir::new(label);
    let root = root_of(dir.path()).unwrap();
    (dir, root)
}

#[test]
fn the_path_picker_skips_generated_trees_and_matches_out_of_order() {
    let (dir, root) = project("files-search");
    for folder in [
        "src",
        "src/swarm",
        "node_modules",
        "node_modules/left-pad",
        "target",
        ".git",
    ] {
        fs::create_dir_all(dir.path().join(folder)).unwrap();
    }
    fs::write(dir.path().join("src/swarm/records.ts"), "x").unwrap();
    fs::write(dir.path().join("src/main.rs"), "x").unwrap();
    fs::write(dir.path().join("node_modules/left-pad/index.js"), "x").unwrap();
    fs::write(dir.path().join("target/debug.log"), "x").unwrap();
    fs::write(dir.path().join(".git/HEAD"), "x").unwrap();

    // A subsequence, not a substring: `swrs` is what a typist actually writes
    // when they mean `src/swarm/records.ts`.
    assert_eq!(
        search_paths(&root, "swrs", 20).unwrap(),
        vec!["src/swarm/records.ts".to_string()]
    );

    // Nothing generated or vendored is ever offered, however deep it is.
    let everything = search_paths(&root, "", 500).unwrap();
    assert!(everything.contains(&"src/main.rs".to_string()));
    for hidden in ["node_modules", "target", ".git"] {
        assert!(
            !everything.iter().any(|path| path.starts_with(hidden)),
            "{hidden} was walked: {everything:?}"
        );
    }

    // The limit is a limit: the picker shows a list, not a repository.
    assert_eq!(search_paths(&root, "", 2).unwrap().len(), 2);
    assert!(search_paths(&root, "nothingmatchesthis", 20)
        .unwrap()
        .is_empty());
}

#[cfg(unix)]
#[test]
fn the_path_picker_never_walks_out_through_a_symlink() {
    // A link to somewhere outside the project cannot be expressed as a
    // contained relative path, so offering it would hand the mission box a
    // path that no other file command would then agree to open.
    let (dir, root) = project("files-search-symlink");
    let outside = TempDir::new("files-search-outside");
    fs::write(outside.path().join("secret.env"), "TOKEN=1").unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).unwrap();
    fs::write(dir.path().join("inside.txt"), "x").unwrap();

    assert_eq!(
        search_paths(&root, "", 100).unwrap(),
        vec!["inside.txt".to_string()]
    );
}

#[test]
fn lists_folders_before_files_and_reports_relative_paths() {
    let (dir, root) = project("files-list");
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(dir.path().join("README.md"), "hello").unwrap();
    fs::write(dir.path().join("src/main.rs"), "fn main() {}").unwrap();

    let listing = list_directory(&root, "").unwrap();
    assert_eq!(listing.path, "");
    assert!(!listing.truncated);
    assert_eq!(listing.entries[0].name, "src");
    assert_eq!(listing.entries[0].kind, EntryKind::Directory);
    assert_eq!(listing.entries[0].size, None);
    assert_eq!(listing.entries[1].name, "README.md");
    assert_eq!(listing.entries[1].size, Some(5));

    let nested = list_directory(&root, "src").unwrap();
    assert_eq!(nested.path, "src");
    assert_eq!(nested.entries[0].path, "src/main.rs");
}

#[test]
fn reads_and_saves_text_round_trip() {
    let (dir, root) = project("files-round-trip");
    fs::write(dir.path().join("note.txt"), "first").unwrap();

    let opened = read_file(&root, "note.txt").unwrap();
    assert_eq!(opened.text, "first");
    assert_eq!(opened.path, "note.txt");

    let saved = write_file(&root, "note.txt", "second", opened.modified_at).unwrap();
    assert_eq!(saved.text, "second");
    assert_eq!(
        fs::read_to_string(dir.path().join("note.txt")).unwrap(),
        "second"
    );
}

#[test]
fn a_file_changed_on_disk_is_not_silently_overwritten() {
    let (dir, root) = project("files-stale");
    fs::write(dir.path().join("shared.txt"), "agent wrote this").unwrap();
    let opened = read_file(&root, "shared.txt").unwrap();

    // An agent writes the same file while the buffer is open. The recorded
    // timestamp is moved back so the check does not depend on clock resolution.
    fs::write(dir.path().join("shared.txt"), "agent wrote more").unwrap();
    let stale = Some(opened.modified_at.unwrap_or(0).saturating_sub(10_000));

    let error = write_file(&root, "shared.txt", "editor would clobber", stale).unwrap_err();
    assert!(error.contains("changed on disk"), "{error}");
    assert_eq!(
        fs::read_to_string(dir.path().join("shared.txt")).unwrap(),
        "agent wrote more"
    );
}

#[test]
fn traversal_absolute_and_control_characters_are_refused() {
    let (_dir, root) = project("files-traversal");

    for hostile in [
        "../outside.txt",
        "src/../../outside.txt",
        "/etc/passwd",
        "nested/../../..",
    ] {
        assert!(
            read_file(&root, hostile).is_err(),
            "{hostile} should not resolve"
        );
        assert!(
            list_directory(&root, hostile).is_err(),
            "{hostile} should not list"
        );
    }

    assert!(read_file(&root, "bad\0name").is_err());
    assert!(read_file(&root, "bad\nname").is_err());
}

#[cfg(unix)]
#[test]
fn a_symlink_pointing_out_of_the_project_is_refused() {
    let (dir, root) = project("files-symlink");
    let outside = TempDir::new("files-symlink-outside");
    fs::write(outside.path().join("secret.txt"), "not yours").unwrap();

    std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).unwrap();

    // The link is visible in the tree — hiding it would be a lie about what is
    // in the folder — but nothing behind it can be opened.
    let listing = list_directory(&root, "").unwrap();
    assert!(listing.entries.iter().any(|entry| entry.name == "escape"));

    let error = read_file(&root, "escape/secret.txt").unwrap_err();
    assert!(error.contains("leaves the project folder"), "{error}");
    assert!(list_directory(&root, "escape").is_err());
}

#[cfg(unix)]
#[test]
fn a_symlinked_parent_cannot_be_used_to_create_outside() {
    let (dir, root) = project("files-symlink-create");
    let outside = TempDir::new("files-symlink-create-outside");
    std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).unwrap();

    let error = create_entry(&root, "escape/planted.txt", EntryKind::File).unwrap_err();
    assert!(error.contains("leaves the project folder"), "{error}");
    assert!(!outside.path().join("planted.txt").exists());
}

#[test]
fn binary_and_oversized_files_are_refused_rather_than_mangled() {
    let (dir, root) = project("files-binary");
    fs::write(dir.path().join("image.png"), [0x89, 0x50, 0x00, 0x01, 0x02]).unwrap();
    let error = read_file(&root, "image.png").unwrap_err();
    assert!(error.contains("binary"), "{error}");

    fs::write(
        dir.path().join("huge.log"),
        vec![b'a'; (MAX_READ_BYTES + 1) as usize],
    )
    .unwrap();
    let error = read_file(&root, "huge.log").unwrap_err();
    assert!(error.contains("2 MB"), "{error}");
}

#[test]
fn create_rename_and_delete_stay_inside_the_project() {
    let (dir, root) = project("files-mutate");
    fs::create_dir(dir.path().join("src")).unwrap();

    let created = create_entry(&root, "src/new.ts", EntryKind::File).unwrap();
    assert_eq!(created, "src/new.ts");
    assert!(dir.path().join("src/new.ts").exists());

    assert!(create_entry(&root, "src/new.ts", EntryKind::File).is_err());
    assert!(create_entry(&root, "../escape.ts", EntryKind::File).is_err());

    let renamed = rename_entry(&root, "src/new.ts", "src/renamed.ts").unwrap();
    assert_eq!(renamed, "src/renamed.ts");
    assert!(rename_entry(&root, "src/renamed.ts", "../escape.ts").is_err());

    delete_entry(&root, "src/renamed.ts").unwrap();
    assert!(!dir.path().join("src/renamed.ts").exists());
}

#[test]
fn an_attachment_lands_inside_the_project_whatever_it_was_called() {
    let (dir, root) = project("files-attach");
    let outside = TempDir::new("files-attach-source");

    let source = outside.path().join("Screen Shot 2026.png");
    fs::write(&source, "pretend png").unwrap();

    let relative = attach_file(&root, &source).unwrap();
    assert_eq!(relative, ".proofstack/attachments/Screen-Shot-2026.png");
    assert!(dir.path().join(&relative).exists());

    // A second file of the same name is kept, not silently overwritten.
    let again = attach_file(&root, &source).unwrap();
    assert_eq!(again, ".proofstack/attachments/1-Screen-Shot-2026.png");
    assert!(dir.path().join(&again).exists());

    // A hostile source name cannot climb out: only its last component is used.
    let sneaky = outside.path().join("....id_rsa");
    fs::write(&sneaky, "key").unwrap();
    let landed = attach_file(&root, &sneaky).unwrap();
    assert!(
        landed.starts_with(".proofstack/attachments/"),
        "{landed} escaped"
    );

    assert!(attach_file(&root, outside.path()).is_err());
    assert!(attach_file(&root, &outside.path().join("missing.png")).is_err());
}

#[test]
fn a_folder_with_contents_is_never_deleted_by_one_click() {
    let (dir, root) = project("files-delete-folder");
    fs::create_dir(dir.path().join("keep")).unwrap();
    fs::write(dir.path().join("keep/work.txt"), "important").unwrap();

    let error = delete_entry(&root, "keep").unwrap_err();
    assert!(error.contains("not empty"), "{error}");
    assert!(dir.path().join("keep/work.txt").exists());

    // The project root is not deletable through this surface at all.
    assert!(delete_entry(&root, "").is_err());

    fs::remove_file(dir.path().join("keep/work.txt")).unwrap();
    delete_entry(&root, "keep").unwrap();
    assert!(!dir.path().join("keep").exists());
}
#[cfg(unix)]
#[test]
fn attachment_copy_rejects_source_symlink_and_skips_destination_symlink() {
    let project = TempDir::new("attachment-symlink-project");
    let outside = TempDir::new("attachment-symlink-source");
    let root = root_of(project.path()).unwrap();
    let source = outside.path().join("image.png");
    fs::write(&source, "image").unwrap();
    let link = outside.path().join("replacement.png");
    std::os::unix::fs::symlink(&source, &link).unwrap();
    assert!(attach_file(&root, &link).is_err());
    let folder = root.join(ATTACHMENT_DIR);
    fs::create_dir_all(&folder).unwrap();
    let secret = outside.path().join("secret.txt");
    fs::write(&secret, "untouched").unwrap();
    std::os::unix::fs::symlink(&secret, folder.join("image.png")).unwrap();
    let path = attach_file(&root, &source).unwrap();
    assert!(path.ends_with("1-image.png"));
    assert_eq!(fs::read_to_string(&secret).unwrap(), "untouched");
}
