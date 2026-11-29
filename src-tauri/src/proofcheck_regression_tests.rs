use super::*;
use crate::proofcheck::{
    detectors, discovery, scan,
    scanners::{OsvScanner, SecurityToolAdapter, Trivy},
};
use crate::testutil::TempDir;

#[test]
fn scan_fixture_inventory_is_stable_scoped_and_handles_nested_unicode_paths() {
    let dir = TempDir::new("scan spaces 智能");
    for path in [
        "src/a.ts",
        "src/hello 世界.ts",
        "packages/a/b/c/d/e/package.json",
        ".env",
        "node_modules/vendor/index.ts",
        "dist/bundle.js",
        "dist/node_modules/ignored.js",
        ".open-next/assets/_next/static/chunks/app.js",
        ".open-next/server-functions/default/.next/server/chunks/app.js",
        "build-device-final2/SourcePackages/checkouts/generated.swift",
        "graphify-out/graph.json",
    ] {
        let file = dir.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(
            file,
            if path.ends_with("package.json") {
                "{}"
            } else {
                "safe"
            },
        )
        .unwrap();
    }
    let files = collect_source_files(dir.path(), 5000);
    assert_eq!(files, collect_source_files(dir.path(), 5000));
    assert!(files.iter().any(|file| file == "src/hello 世界.ts"));
    assert!(files.iter().any(|file| file == ".env"));
    assert!(!files.iter().any(|file| {
        file.contains("node_modules")
            || file.starts_with("dist/")
            || file.starts_with(".open-next/")
            || file.starts_with("build-device-final2/")
            || file.starts_with("graphify-out/")
    }));
    let artifacts = collect_artifact_files(dir.path(), 5000);
    assert_eq!(artifacts.len(), 3);
    assert!(artifacts.iter().any(|file| file == "dist/bundle.js"));
    assert!(artifacts
        .iter()
        .any(|file| file == ".open-next/assets/_next/static/chunks/app.js"));
    assert!(artifacts
        .iter()
        .any(|file| { file == ".open-next/server-functions/default/.next/server/chunks/app.js" }));
    assert!(discovery::discover(dir.path())
        .manifests
        .iter()
        .any(|file| file == "packages/a/b/c/d/e/package.json"));
    assert!(proofcheck_read_file(dir.path(), "../outside.ts").is_none());
}

#[test]
fn generated_output_uses_only_the_redacted_secret_detector() {
    let dir = TempDir::new("scan-generated-boundary");
    let artifact = dir.path().join(".open-next/server/default/app.html");
    fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    fs::write(
        &artifact,
        "-----BEGIN PRIVATE KEY-----\nnew Function(req.query.q); db.query(`SELECT ${params.id}`); fetch(req.query.url);",
    )
    .unwrap();

    let files = collect_source_files(dir.path(), 5000);
    assert!(files.is_empty());
    let artifacts = collect_artifact_files(dir.path(), 5000);
    assert_eq!(artifacts, vec![".open-next/server/default/app.html"]);

    let report = detectors::scan(
        &artifacts,
        &|path| proofcheck_read_file(dir.path(), path),
        1,
    );
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.code == "source:private-key"));
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.code.contains("sql") || finding.code.contains("ssrf")));
    let serialized = serde_json::to_string(&report.findings).unwrap();
    assert!(!serialized.contains("PRIVATE KEY"));
}

#[test]
fn scan_fixture_empty_large_binary_and_malformed_files_do_not_crash_or_mutate() {
    let dir = TempDir::new("scan-boundaries");
    assert!(collect_source_files(dir.path(), 20).is_empty());
    assert!(discovery::discover(dir.path()).is_empty);
    for index in 0..1200 {
        fs::write(
            dir.path().join(format!("file-{index:04}.ts")),
            "export const safe = true;",
        )
        .unwrap();
    }
    assert_eq!(collect_source_files(dir.path(), 37).len(), 37);
    fs::write(dir.path().join("binary.ts"), [0, 255, 1]).unwrap();
    fs::write(dir.path().join("large.ts"), vec![b'x'; 4 * 1024 * 1024 + 1]).unwrap();
    fs::write(dir.path().join("package.json"), "{\n broken\n}").unwrap();
    assert!(proofcheck_read_file(dir.path(), "binary.ts").is_none());
    assert!(proofcheck_read_file(dir.path(), "large.ts").is_none());
    assert!(proofcheck_read_file(dir.path(), "missing.ts").is_none());
    let report = detectors::scan(
        &["package.json".into()],
        &|path| proofcheck_read_file(dir.path(), path),
        1,
    );
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].status, scan::FindingStatus::Confirmed);
    assert_eq!(report.findings[0].start_line, Some(2));
    assert_eq!(
        fs::read_to_string(dir.path().join("package.json")).unwrap(),
        "{\n broken\n}"
    );
}

#[cfg(unix)]
#[test]
fn scan_fixture_symlinks_special_files_and_permissions_are_not_followed() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = TempDir::new("scan-links");
    let outside = TempDir::new("scan-outside");
    fs::write(outside.path().join("package.json"), "{}").unwrap();
    symlink(
        outside.path().join("package.json"),
        dir.path().join("package.json"),
    )
    .unwrap();
    symlink(outside.path(), dir.path().join("linked-folder")).unwrap();
    assert!(discovery::discover(dir.path()).manifests.is_empty());
    assert!(collect_source_files(dir.path(), 100).is_empty());
    assert!(proofcheck_read_file(dir.path(), "package.json").is_none());
    fs::write(dir.path().join("locked.ts"), "safe").unwrap();
    fs::set_permissions(dir.path().join("locked.ts"), fs::Permissions::from_mode(0)).unwrap();
    assert!(proofcheck_read_file(dir.path(), "locked.ts").is_none());
    let fifo =
        std::ffi::CString::new(dir.path().join("pipe.ts").as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert!(proofcheck_read_file(dir.path(), "pipe.ts").is_none());
}

#[test]
fn malformed_scanner_output_never_counts_as_a_clean_report() {
    for raw in ["", "{}", "not json", "{\"results\":", "{\"Results\":null}"] {
        assert!(!OsvScanner.valid_output(raw));
        assert!(!Trivy.valid_output(raw));
    }
    assert!(OsvScanner.valid_output("{\"results\":[]}"));
    assert!(Trivy.valid_output("{\"Results\":[]}"));
}

#[test]
fn incomplete_checks_never_establish_launch_readiness() {
    let result = scan::score(&[], &scan::EvaluatedStages::default(), scan::ScanMode::Full);
    assert_eq!(result.verdict, scan::Verdict::Inconclusive);
    assert_eq!(result.security_score, None);
}

#[cfg(unix)]
#[test]
fn command_output_is_bounded_and_timeout_stops_descendant_pipes() {
    let dir = TempDir::new("scan-command");
    let before = std::time::Instant::now();
    let output = runtime::run_project_command_cancellable(
        dir.path(),
        "/bin/sh",
        &[
            "-c".into(),
            "while :; do printf 'bounded-output'; done".into(),
        ],
        150,
        256,
        &|| false,
    );
    assert!(before.elapsed() < std::time::Duration::from_secs(3));
    assert_eq!(output.code, None);
    assert!(output.stdout.len() <= 256);
    let cancelled = runtime::run_project_command_cancellable(
        dir.path(),
        "/bin/sh",
        &["-c".into(), "touch should-not-exist".into()],
        1000,
        256,
        &|| true,
    );
    assert!(!cancelled.ran);
    assert!(!dir.path().join("should-not-exist").exists());
}
