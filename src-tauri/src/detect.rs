use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// Directories never worth walking: vendored code, build output, VCS internals.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    "Pods",
    ".build",
];

/// ponytail: shallow, bounded scan — names only, never file contents (except
/// package.json below). Raise these if detection starts missing real projects.
const MAX_DEPTH: usize = 2;
const MAX_ENTRIES: usize = 4000;
const MAX_PACKAGE_JSON_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetectionResult {
    pub is_git_repo: bool,
    pub languages: Vec<String>,
    pub framework: Option<String>,
    pub is_empty: bool,
}

/// Names and extensions gathered from a bounded walk of the project root.
#[derive(Default)]
struct Scan {
    names: BTreeSet<String>,
    extensions: BTreeSet<String>,
    entries: usize,
}

impl Scan {
    fn has_any(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.names.contains(*n))
    }

    fn has_ext(&self, extensions: &[&str]) -> bool {
        extensions.iter().any(|e| self.extensions.contains(*e))
    }
}

fn walk(dir: &Path, depth: usize, scan: &mut Scan) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };

    for entry in entries.flatten() {
        if scan.entries >= MAX_ENTRIES {
            return;
        }
        scan.entries += 1;

        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);

        if let Some(ext) = Path::new(&name).extension() {
            scan.extensions.insert(ext.to_string_lossy().to_lowercase());
        }
        scan.names.insert(name.clone());

        if is_dir && depth < MAX_DEPTH && !SKIP_DIRS.contains(&name.as_str()) {
            walk(&entry.path(), depth + 1, scan);
        }
    }
}

/// Reads only the dependency *names* declared in package.json.
fn package_json_dependencies(root: &Path) -> BTreeSet<String> {
    let mut deps = BTreeSet::new();
    let path = root.join("package.json");

    match fs::metadata(&path) {
        Ok(meta) if meta.len() <= MAX_PACKAGE_JSON_BYTES => {}
        _ => return deps,
    }

    let Ok(text) = fs::read_to_string(&path) else {
        return deps;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return deps;
    };

    for field in ["dependencies", "devDependencies"] {
        if let Some(map) = json.get(field).and_then(|v| v.as_object()) {
            deps.extend(map.keys().cloned());
        }
    }
    deps
}

fn detect_languages(scan: &Scan) -> Vec<String> {
    let mut languages = Vec::new();

    if scan.has_any(&["package.json", "tsconfig.json"])
        || scan.has_ext(&["js", "jsx", "ts", "tsx", "mjs", "cjs"])
    {
        languages.push("JavaScript/TypeScript".to_string());
    }
    if scan.has_any(&["Cargo.toml"]) || scan.has_ext(&["rs"]) {
        languages.push("Rust".to_string());
    }
    if scan.has_any(&["Package.swift"]) || scan.has_ext(&["swift", "xcodeproj", "xcworkspace"]) {
        languages.push("Swift".to_string());
    }
    if scan.has_any(&["pyproject.toml", "requirements.txt", "setup.py"]) || scan.has_ext(&["py"]) {
        languages.push("Python".to_string());
    }
    if scan.has_any(&["pom.xml", "build.gradle", "build.gradle.kts"]) || scan.has_ext(&["java"]) {
        languages.push("Java".to_string());
    }

    languages
}

fn detect_framework(scan: &Scan, deps: &BTreeSet<String>) -> Option<String> {
    // Config filenames first — they are the strongest signal.
    let by_config: &[(&str, &str)] = &[
        ("next.config.js", "Next.js"),
        ("next.config.mjs", "Next.js"),
        ("next.config.ts", "Next.js"),
        ("nuxt.config.ts", "Nuxt"),
        ("svelte.config.js", "SvelteKit"),
        ("astro.config.mjs", "Astro"),
        ("angular.json", "Angular"),
        ("manage.py", "Django"),
        ("Package.swift", "Swift Package Manager"),
        ("pom.xml", "Maven"),
        ("build.gradle", "Gradle"),
        ("build.gradle.kts", "Gradle"),
    ];
    for (name, framework) in by_config {
        if scan.names.contains(*name) {
            return Some((*framework).to_string());
        }
    }

    // Tauri looks like a plain JS app until you spot the Rust sidecar.
    if scan.names.contains("src-tauri") || deps.contains("@tauri-apps/api") {
        return Some("Tauri".to_string());
    }

    let by_dependency: &[(&str, &str)] = &[
        ("next", "Next.js"),
        ("@angular/core", "Angular"),
        ("@nestjs/core", "NestJS"),
        ("nuxt", "Nuxt"),
        ("svelte", "Svelte"),
        ("vue", "Vue"),
        ("react-native", "React Native"),
        ("express", "Express"),
        ("react", "React"),
    ];
    for (dep, framework) in by_dependency {
        if deps.contains(*dep) {
            return Some((*framework).to_string());
        }
    }

    if scan.names.contains("vite.config.ts") || scan.names.contains("vite.config.js") {
        return Some("Vite".to_string());
    }
    None
}

/// Inspects a directory by filename and extension only.
pub fn detect(root: &Path) -> ProjectDetectionResult {
    let mut scan = Scan::default();
    walk(root, 0, &mut scan);

    let deps = package_json_dependencies(root);

    ProjectDetectionResult {
        is_git_repo: root.join(".git").is_dir(),
        languages: detect_languages(&scan),
        framework: detect_framework(&scan, &deps),
        is_empty: scan.entries == 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn touch(dir: &Path, name: &str) {
        if let Some(parent) = Path::new(name).parent() {
            fs::create_dir_all(dir.join(parent)).unwrap();
        }
        fs::write(dir.join(name), "").unwrap();
    }

    #[test]
    fn empty_folder_detects_nothing() {
        let tmp = TempDir::new("detect-empty");
        let result = detect(tmp.path());

        assert!(result.is_empty);
        assert!(!result.is_git_repo);
        assert!(result.languages.is_empty());
        assert_eq!(result.framework, None);
    }

    #[test]
    fn detects_git_repository() {
        let tmp = TempDir::new("detect-git");
        fs::create_dir_all(tmp.path().join(".git")).unwrap();

        assert!(detect(tmp.path()).is_git_repo);
    }

    #[test]
    fn detects_languages_by_manifest_and_extension() {
        let tmp = TempDir::new("detect-langs");
        touch(tmp.path(), "package.json");
        touch(tmp.path(), "Cargo.toml");
        touch(tmp.path(), "Package.swift");
        touch(tmp.path(), "requirements.txt");
        touch(tmp.path(), "pom.xml");

        let languages = detect(tmp.path()).languages;

        assert_eq!(
            languages,
            vec!["JavaScript/TypeScript", "Rust", "Swift", "Python", "Java"]
        );
    }

    #[test]
    fn detects_language_from_nested_source_files() {
        let tmp = TempDir::new("detect-nested");
        touch(tmp.path(), "src/main.py");

        assert_eq!(detect(tmp.path()).languages, vec!["Python"]);
    }

    #[test]
    fn skips_vendored_directories() {
        let tmp = TempDir::new("detect-skip");
        touch(tmp.path(), "node_modules/left-pad/index.rs");

        assert!(!detect(tmp.path()).languages.contains(&"Rust".to_string()));
    }

    #[test]
    fn detects_framework_from_config_filename() {
        let tmp = TempDir::new("detect-next");
        touch(tmp.path(), "package.json");
        touch(tmp.path(), "next.config.js");

        assert_eq!(detect(tmp.path()).framework.as_deref(), Some("Next.js"));
    }

    #[test]
    fn detects_framework_from_package_json_dependencies() {
        let tmp = TempDir::new("detect-react");
        fs::write(
            tmp.path().join("package.json"),
            r#"{"dependencies":{"react":"19.0.0"},"devDependencies":{"vite":"7"}}"#,
        )
        .unwrap();

        assert_eq!(detect(tmp.path()).framework.as_deref(), Some("React"));
    }

    #[test]
    fn detects_tauri_over_plain_react() {
        let tmp = TempDir::new("detect-tauri");
        fs::write(
            tmp.path().join("package.json"),
            r#"{"dependencies":{"react":"19.0.0","@tauri-apps/api":"2"}}"#,
        )
        .unwrap();

        assert_eq!(detect(tmp.path()).framework.as_deref(), Some("Tauri"));
    }

    #[test]
    fn malformed_package_json_does_not_panic() {
        let tmp = TempDir::new("detect-badjson");
        fs::write(tmp.path().join("package.json"), "{ not json").unwrap();

        assert_eq!(detect(tmp.path()).framework, None);
        assert_eq!(detect(tmp.path()).languages, vec!["JavaScript/TypeScript"]);
    }
}
