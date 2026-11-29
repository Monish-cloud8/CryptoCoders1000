//! Read-only project intelligence.
//!
//! Everything here inspects the selected project and nothing else. No file is
//! written, no command is executed, and no path outside the canonicalized
//! project root is ever opened. Contents are only ever read through
//! [`read_text_file`], which enforces every exclusion in one place.

use crate::detect;
use crate::excerpt;
use crate::git::{self, GitContext};
use crate::limits::ContextLimits;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Dependency folders, build output and VCS internals. Never walked, never read.
const EXCLUDED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    "DerivedData",
    "coverage",
    "vendor",
    "Pods",
    "secrets",
    "credentials",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    ".build",
    ".turbo",
    ".cache",
    ".terraform",
];

/// Extensions that are binary, compiled or otherwise not safe to read as text.
const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "icns", "tiff", "psd", "ai", "mp4", "mov",
    "avi", "mkv", "webm", "mp3", "wav", "flac", "ogg", "zip", "tar", "gz", "bz2", "xz", "7z",
    "rar", "jar", "war", "exe", "dll", "so", "dylib", "bin", "class", "pyc", "pyo", "o", "a",
    "wasm", "pdf", "woff", "woff2", "ttf", "otf", "eot", "db", "sqlite", "sqlite3", "lock",
    "lockb", "keystore", "jks", "p12", "pfx", "pem", "key", "crt", "cer", "der",
];

/// Extensions the relevant-file selector is allowed to consider.
const TEXT_EXTENSIONS: &[&str] = &[
    "ts",
    "tsx",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "rs",
    "py",
    "swift",
    "java",
    "kt",
    "kts",
    "go",
    "rb",
    "php",
    "c",
    "h",
    "cc",
    "cpp",
    "hpp",
    "cs",
    "m",
    "mm",
    "css",
    "scss",
    "sass",
    "less",
    "html",
    "json",
    "yaml",
    "yml",
    "toml",
    "md",
    "mdx",
    "txt",
    "sql",
    "sh",
    "bash",
    "zsh",
    "graphql",
    "gql",
    "vue",
    "svelte",
    "astro",
    "xml",
    "gradle",
    "properties",
    "cfg",
    "ini",
    "conf",
];

/// Configuration files worth surfacing by name.
const IMPORTANT_FILES: &[&str] = &[
    "package.json",
    "tsconfig.json",
    "vite.config.ts",
    "vite.config.js",
    "next.config.js",
    "next.config.ts",
    "svelte.config.js",
    "astro.config.mjs",
    "angular.json",
    "Cargo.toml",
    "tauri.conf.json",
    "pyproject.toml",
    "requirements.txt",
    "setup.py",
    "manage.py",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "Package.swift",
    "Makefile",
    "Dockerfile",
    "docker-compose.yml",
    "README.md",
    ".gitignore",
    "eslint.config.js",
    ".prettierrc",
];

/// Config files whose text is scanned for references to candidate files.
const REFERENCE_FILES: &[&str] = &["package.json", "tsconfig.json", "Cargo.toml"];

const ENTRY_POINTS: &[&str] = &[
    "main.rs",
    "lib.rs",
    "mod.rs",
    "main.tsx",
    "main.ts",
    "index.ts",
    "index.tsx",
    "index.js",
    "App.tsx",
    "App.ts",
    "app.tsx",
    "__init__.py",
    "__main__.py",
    "main.py",
    "Main.java",
    "App.java",
    "main.go",
    "main.swift",
    "App.swift",
];

/// Files that look relevant to almost every request. They are demoted unless
/// the request names them or their contents turn out to match.
const GENERIC_FILES: &[&str] = &[
    "README.md",
    "readme.md",
    "LICENSE",
    "CHANGELOG.md",
    "package.json",
    "package-lock.json",
    "tsconfig.json",
    "tsconfig.node.json",
    "Cargo.toml",
    "Cargo.lock",
    "tauri.conf.json",
    "main.rs",
    "lib.rs",
    "build.rs",
    ".gitignore",
    ".prettierrc",
];

/// How much a generic file loses when nothing in the request points at it.
const GENERIC_PENALTY: u32 = 4;

const SOURCE_DIRS: &[&str] = &[
    "src",
    "app",
    "lib",
    "components",
    "pages",
    "routes",
    "server",
    "api",
    "hooks",
    "features",
    "modules",
    "services",
    "views",
    "screens",
];

const STOPWORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "when", "from", "into", "should", "would",
    "could", "please", "make", "use", "using", "then", "than", "have", "has", "are", "was", "but",
    "not", "you", "your", "our", "its", "it's", "can", "all", "any", "new", "let", "get", "set",
    "want", "need", "like", "also", "code", "changes", "update", "updates",
];

/// Request words worth retaining for combinations, but too vague to support an
/// affected-file claim on their own.
const LOW_INFORMATION_TERMS: &[&str] = &[
    "page", "app", "file", "files", "change", "add", "saved", "build", "run", "project", "settings",
];

pub fn is_low_information_term(term: &str) -> bool {
    LOW_INFORMATION_TERMS.contains(&term)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileTreeEntry {
    /// Path relative to the project root. Never absolute, never escapes root.
    pub path: String,
    pub name: String,
    pub is_directory: bool,
    pub depth: usize,
}

/// A file the deterministic selector considers worth looking at, optionally with
/// a bounded, line-numbered excerpt of its contents.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelevantFile {
    /// `path` was the pre-excerpt name.
    #[serde(alias = "path")]
    pub relative_path: String,
    pub reasons: Vec<String>,
    /// `score` was the pre-excerpt name.
    #[serde(alias = "score")]
    pub relevance_score: u32,
    #[serde(default)]
    pub language: Option<String>,
    pub size_bytes: u64,
    #[serde(default)]
    pub content_preview: Option<String>,
    #[serde(default)]
    pub content_truncated: bool,
    /// 1-based inclusive line range of the excerpt; 0 when there is none.
    #[serde(default)]
    pub start_line: usize,
    #[serde(default)]
    pub end_line: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectContext {
    pub project_path: String,
    pub project_name: String,
    pub languages: Vec<String>,
    pub frameworks: Vec<String>,
    /// Older stored contexts carried flat git fields; they are not rendered for
    /// an archived plan, so an empty snapshot is the safe migration.
    #[serde(default)]
    pub git: GitContext,
    pub important_files: Vec<String>,
    pub limited_file_tree: Vec<FileTreeEntry>,
    pub tree_truncated: bool,
    pub likely_build_commands: Vec<String>,
    pub likely_test_commands: Vec<String>,
    pub relevant_files: Vec<RelevantFile>,
    pub context_warnings: Vec<String>,
    pub total_entries_scanned: usize,
    pub is_large_project: bool,
    pub relevance_confidence_low: bool,
    /// Characters of file content included across every excerpt.
    #[serde(default)]
    pub total_context_chars: usize,
    #[serde(default)]
    pub context_limit_reached: bool,
    #[serde(default)]
    pub limits: ContextLimits,
}

fn lower_extension(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
}

/// Names that suggest secrets, keys or credentials. Deliberately broad: a false
/// positive costs one skipped file, a false negative leaks a key.
pub fn is_secret_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if lower == ".env" || lower.starts_with(".env.") || lower.ends_with(".env") {
        return true;
    }
    const MARKERS: &[&str] = &[
        "secret",
        "credential",
        "password",
        "passwd",
        "apikey",
        "api_key",
        "api-key",
        "token",
        "private_key",
        "privatekey",
        "id_rsa",
        "id_dsa",
        "id_ecdsa",
        "keystore",
        "htpasswd",
        ".pem",
        ".p12",
        ".pfx",
        ".jks",
    ];
    MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Lock files are detected by name for package-manager hints but never read.
pub fn is_lock_file(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.ends_with(".lock")
        || lower.ends_with("-lock.json")
        || lower.ends_with("-lock.yaml")
        || lower == "bun.lockb"
}

pub fn is_binary_name(name: &str) -> bool {
    lower_extension(name)
        .map(|ext| BINARY_EXTENSIONS.contains(&ext.as_str()))
        .unwrap_or(false)
}

fn is_text_name(name: &str) -> bool {
    lower_extension(name)
        .map(|ext| TEXT_EXTENSIONS.contains(&ext.as_str()))
        .unwrap_or(false)
}

fn is_test_file(relative: &str, name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.starts_with("test_")
        || lower.ends_with("_test.rs")
        || relative.starts_with("tests/")
        || relative.contains("/tests/")
        || relative.contains("/__tests__/")
}

/// Resolves a project-relative path, refusing anything that escapes the root or
/// passes through an excluded or secret-looking segment.
pub fn resolve_within(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let candidate = Path::new(relative);
    if candidate.is_absolute() {
        return Err("Only project-relative paths are allowed.".to_string());
    }

    for component in candidate.components() {
        match component {
            Component::Normal(_) => {}
            _ => return Err("Path traversal is not allowed.".to_string()),
        }
    }

    // The root is canonicalized here too: comparing a canonical child against a
    // non-canonical root would reject valid paths and, worse, could be fooled.
    let root = fs::canonicalize(root)
        .map_err(|_| "The project folder is no longer reachable.".to_string())?;

    let resolved = fs::canonicalize(root.join(candidate))
        .map_err(|_| "That file is not available inside the project.".to_string())?;

    if !resolved.starts_with(&root) {
        return Err("That path resolves outside the project folder.".to_string());
    }

    let inside = resolved
        .strip_prefix(&root)
        .map_err(|_| "That path resolves outside the project folder.".to_string())?;

    for component in inside.components() {
        let Component::Normal(segment) = component else {
            return Err("Path traversal is not allowed.".to_string());
        };
        let segment = segment.to_string_lossy();
        if EXCLUDED_DIRS.contains(&segment.as_ref()) {
            return Err(format!("`{segment}` is excluded from project reads."));
        }
        if is_secret_name(&segment) {
            return Err("That file looks like it holds secrets and is never read.".to_string());
        }
    }

    Ok(resolved)
}

/// The only way FlagForge AI reads a project file: inside the root, not excluded,
/// not a secret, not a lock file, not binary, and under the size ceiling.
pub fn read_text_file(
    root: &Path,
    relative: &str,
    limits: &ContextLimits,
) -> Result<String, String> {
    let path = resolve_within(root, relative)?;

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    if is_lock_file(&name) {
        return Err("Lock files are only detected by name, never read.".to_string());
    }
    if is_binary_name(&name) {
        return Err("Binary files are never read.".to_string());
    }

    let meta = fs::metadata(&path).map_err(|_| "That file could not be inspected.".to_string())?;
    if !meta.is_file() {
        return Err("That path is not a file.".to_string());
    }
    if meta.len() > limits.max_read_bytes {
        return Err(format!(
            "That file is larger than the {} KB read limit.",
            limits.max_read_bytes / 1024
        ));
    }

    let bytes = fs::read(&path).map_err(|_| "That file could not be read.".to_string())?;
    if bytes.contains(&0) {
        return Err("That file looks binary and was not read.".to_string());
    }

    String::from_utf8(bytes).map_err(|_| "That file is not valid UTF-8 text.".to_string())
}

struct ScannedFile {
    relative: String,
    name: String,
    depth: usize,
    size: u64,
}

#[derive(Default)]
struct Walk {
    tree: Vec<FileTreeEntry>,
    files: Vec<ScannedFile>,
    important: BTreeSet<String>,
    root_names: BTreeSet<String>,
    total_entries: usize,
    tree_truncated: bool,
    skipped_secrets: usize,
    unreadable_dirs: usize,
}

fn walk(root: &Path, dir: &Path, depth: usize, state: &mut Walk, limits: &ContextLimits) {
    let Ok(read) = fs::read_dir(dir) else {
        state.unreadable_dirs += 1;
        return;
    };

    let mut entries: Vec<(String, bool, PathBuf)> = read
        .flatten()
        .map(|entry| {
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            (
                entry.file_name().to_string_lossy().into_owned(),
                is_dir,
                entry.path(),
            )
        })
        .collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    for (name, is_dir, path) in entries {
        if state.total_entries >= limits.max_scanned_entries {
            state.tree_truncated = true;
            return;
        }
        if is_secret_name(&name) {
            state.skipped_secrets += 1;
            continue;
        }
        if is_dir && EXCLUDED_DIRS.contains(&name.as_str()) {
            continue;
        }

        state.total_entries += 1;

        let relative = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| name.clone());

        if depth == 0 {
            state.root_names.insert(name.clone());
        }
        if IMPORTANT_FILES.contains(&name.as_str()) && depth <= 1 {
            state.important.insert(relative.clone());
        }

        if depth <= limits.max_tree_depth {
            if state.tree.len() < limits.max_tree_entries {
                state.tree.push(FileTreeEntry {
                    path: relative.clone(),
                    name: name.clone(),
                    is_directory: is_dir,
                    depth,
                });
            } else {
                state.tree_truncated = true;
            }
        }

        if !is_dir {
            if let Ok(meta) = fs::metadata(&path) {
                if is_text_name(&name)
                    && !is_lock_file(&name)
                    && meta.len() <= limits.max_read_bytes
                    && state.files.len() < limits.max_candidate_files
                {
                    state.files.push(ScannedFile {
                        relative: relative.clone(),
                        name: name.clone(),
                        depth,
                        size: meta.len(),
                    });
                }
            }
        }

        if is_dir && depth < limits.max_walk_depth {
            walk(root, &path, depth + 1, state, limits);
        }
    }
}

fn package_manager(root_names: &BTreeSet<String>) -> &'static str {
    if root_names.contains("pnpm-lock.yaml") {
        "pnpm"
    } else if root_names.contains("yarn.lock") {
        "yarn"
    } else if root_names.contains("bun.lockb") {
        "bun"
    } else {
        "npm"
    }
}

/// Suggestions only. FlagForge AI never runs these.
fn likely_commands(
    root: &Path,
    state: &Walk,
    limits: &ContextLimits,
) -> (Vec<String>, Vec<String>) {
    let mut build = Vec::new();
    let mut test = Vec::new();
    let names = &state.root_names;

    if names.contains("package.json") {
        let manager = package_manager(names);
        let scripts = read_text_file(root, "package.json", limits)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|json| json.get("scripts").cloned())
            .and_then(|scripts| scripts.as_object().cloned())
            .unwrap_or_default();

        // `start` and `dev` first: they are how the project is *run*, which is
        // what the final "how to check this yourself" instructions need. Without
        // them FlagForge AI could only ever offer a build command for a project
        // that has a perfectly good start script.
        for script in ["start", "dev", "build", "typecheck", "lint"] {
            if scripts.contains_key(script) {
                build.push(if manager == "npm" && script == "start" {
                    "npm start".to_string()
                } else {
                    format!("{manager} run {script}")
                });
            }
        }
        for script in ["test", "test:unit"] {
            if scripts.contains_key(script) {
                build.retain(|command| command != &format!("{manager} run {script}"));
                test.push(if manager == "npm" && script == "test" {
                    "npm test".to_string()
                } else {
                    format!("{manager} run {script}")
                });
            }
        }
    }
    if names.contains("Cargo.toml") {
        build.push("cargo build".to_string());
        test.push("cargo test".to_string());
    }
    if names.contains("pyproject.toml") || names.contains("requirements.txt") {
        test.push("pytest".to_string());
    }
    if names.contains("pom.xml") {
        build.push("mvn -q package".to_string());
        test.push("mvn test".to_string());
    }
    if names.contains("build.gradle") || names.contains("build.gradle.kts") {
        build.push("./gradlew build".to_string());
        test.push("./gradlew test".to_string());
    }
    if names.contains("Package.swift") {
        build.push("swift build".to_string());
        test.push("swift test".to_string());
    }

    (build, test)
}

pub fn prompt_tokens(prompt: &str) -> BTreeSet<String> {
    prompt
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.len() >= 3 && !STOPWORDS.contains(word))
        .map(|word| word.to_string())
        .collect()
}

fn split_identifier(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| part.len() >= 3)
        .map(|part| part.to_string())
        .collect()
}

fn request_has(tokens: &BTreeSet<String>, choices: &[&str]) -> bool {
    choices.iter().any(|choice| tokens.contains(*choice))
}

/// Cheap name-only hints decide which bounded files are worth opening. They do
/// not become affected-area evidence until contents confirm them.
fn structural_candidate(file: &ScannedFile, tokens: &BTreeSet<String>) -> Option<&'static str> {
    let name = file.name.to_lowercase();
    let extension = lower_extension(&name);

    if request_has(tokens, &["theme", "appearance", "color", "colour"])
        && matches!(extension.as_deref(), Some("css" | "scss" | "sass" | "less"))
    {
        return Some("Theme request candidate");
    }
    if request_has(tokens, &["page", "view", "screen", "settings"])
        && ["app", "sidebar", "nav", "route", "router", "view"]
            .iter()
            .any(|part| name.contains(part))
    {
        return Some("Navigation request candidate");
    }
    if request_has(
        tokens,
        &[
            "save",
            "saved",
            "persist",
            "storage",
            "restart",
            "preference",
        ],
    ) && ["store", "storage", "preference", "setting"]
        .iter()
        .any(|part| name.contains(part))
    {
        return Some("Persistence request candidate");
    }
    None
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn matching_tokens(line: &str, tokens: &BTreeSet<String>) -> BTreeSet<String> {
    let line_words = words(line);
    tokens
        .iter()
        .filter(|token| {
            line_words.iter().any(|word| {
                word == *token || (!is_low_information_term(token) && word.contains(token.as_str()))
            })
        })
        .cloned()
        .collect()
}

fn token_is_quoted(line: &str, token: &str) -> bool {
    let lower = line.to_lowercase();
    lower.match_indices(token).any(|(index, _)| {
        let prefix = &lower[..index];
        prefix.matches('"').count() % 2 == 1 || prefix.matches('\'').count() % 2 == 1
    })
}

fn is_comment_line(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("//")
        || line.starts_with("/*")
        || line.starts_with('*')
        || line.starts_with("<!--")
        || line.starts_with("# ")
}

fn is_documentation_file(relative: &str) -> bool {
    let lower = relative.to_lowercase();
    lower.starts_with("docs/")
        || lower.contains("/docs/")
        || [".md", ".mdx", ".rst", ".adoc"]
            .iter()
            .any(|extension| lower.ends_with(extension))
}

fn is_fixture_file(relative: &str) -> bool {
    let lower = relative.to_lowercase();
    lower.starts_with("fixtures/")
        || lower.contains("/fixtures/")
        || lower.starts_with("testdata/")
        || lower.contains("/testdata/")
        || lower.contains("__fixtures__")
}

fn production_source<'a>(relative: &str, text: &'a str) -> &'a str {
    if is_test_file(relative, relative) || is_fixture_file(relative) {
        return "";
    }
    text.split("#[cfg(test)]").next().unwrap_or(text)
}

fn structural_evidence(relative: &str, text: &str, tokens: &BTreeSet<String>) -> Vec<&'static str> {
    let lower = text.to_lowercase();
    let mut evidence = Vec::new();

    if request_has(tokens, &["theme", "appearance", "color", "colour"])
        && ([
            "color-scheme",
            "data-theme",
            "prefers-color-scheme",
            "--theme",
        ]
        .iter()
        .any(|signal| lower.contains(signal))
            || (relative.ends_with(".css") && lower.contains(":root") && lower.contains("--")))
    {
        evidence.push("Structural match: theme or CSS tokens");
    }
    if request_has(tokens, &["page", "view", "screen", "settings"])
        && [
            "nav_items",
            "onnavigate",
            "createbrowserrouter",
            "<route",
            "view ===",
            "usestate<view",
        ]
        .iter()
        .any(|signal| lower.contains(signal))
    {
        evidence.push("Structural match: navigation or view routing");
    }
    if request_has(
        tokens,
        &[
            "save",
            "saved",
            "persist",
            "storage",
            "restart",
            "preference",
        ],
    ) && [
        "localstorage",
        "sessionstorage",
        "tauri_plugin_store",
        "store::",
        "preferences",
        "set_item",
        "get_item",
    ]
    .iter()
    .any(|signal| lower.contains(signal))
    {
        evidence.push("Structural match: preference persistence");
    }
    evidence
}

/// Records where request terms occurred. Scores are deliberately capped by
/// evidence class, so repeated comments or fixtures cannot imitate source code.
fn content_evidence(relative: &str, text: &str, tokens: &BTreeSet<String>) -> Vec<(u32, String)> {
    let whole_file_is_test = is_test_file(relative, relative) || is_fixture_file(relative);
    let documentation = is_documentation_file(relative);
    let mut in_test_section = whole_file_is_test;
    let mut executable = BTreeSet::new();
    let mut comments = BTreeSet::new();
    let mut strings = BTreeSet::new();
    let mut tests = BTreeSet::new();
    let mut docs = BTreeSet::new();
    let mut executable_lines = Vec::new();

    for (index, line) in text.lines().enumerate() {
        if line.contains("#[cfg(test)]") || line.trim_start().starts_with("mod tests") {
            in_test_section = true;
        }
        let matched = matching_tokens(line, tokens);
        if matched.is_empty() {
            continue;
        }
        if in_test_section {
            tests.extend(matched);
        } else if documentation {
            docs.extend(matched);
        } else if is_comment_line(line) {
            comments.extend(matched);
        } else if matched.iter().all(|token| token_is_quoted(line, token)) {
            strings.extend(matched);
        } else {
            executable.extend(matched.clone());
            executable_lines.push((index, matched));
        }
    }

    let related: BTreeSet<String> = executable_lines
        .iter()
        .flat_map(|(line, _)| {
            executable_lines
                .iter()
                .filter(move |(other, _)| line.abs_diff(*other) <= 2)
                .flat_map(|(_, matched)| matched.iter().cloned())
        })
        .collect();
    let mut evidence = Vec::new();
    if related.len() >= 2 && related.iter().any(|term| !is_low_information_term(term)) {
        evidence.push((
            7,
            format!(
                "Executable source matches related request terms ({})",
                related.into_iter().collect::<Vec<_>>().join(", ")
            ),
        ));
    } else if !executable.is_empty() {
        let weight = if executable.iter().any(|term| !is_low_information_term(term)) {
            3
        } else {
            1
        };
        evidence.push((
            weight,
            format!(
                "Executable source matches request ({})",
                executable.into_iter().collect::<Vec<_>>().join(", ")
            ),
        ));
    }

    for (label, matched) in [
        ("String literal", strings),
        ("Comment", comments),
        ("Test or fixture", tests),
        ("Documentation", docs),
    ] {
        if !matched.is_empty() {
            evidence.push((
                1,
                format!(
                    "{label} matches request ({})",
                    matched.into_iter().collect::<Vec<_>>().join(", ")
                ),
            ));
        }
    }
    evidence
}

/// Text of the safe configuration files, used to spot references to candidates.
fn reference_text(root: &Path, state: &Walk, limits: &ContextLimits) -> String {
    REFERENCE_FILES
        .iter()
        .filter(|name| state.root_names.contains(**name))
        .filter_map(|name| read_text_file(root, name, limits).ok())
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
}

/// Deterministic first pass over names, paths and configuration references. No
/// file contents are read here beyond the safe config files.
fn rank_by_name(
    files: &[ScannedFile],
    tokens: &BTreeSet<String>,
    important: &BTreeSet<String>,
    frameworks: &[String],
    references: &str,
    limits: &ContextLimits,
) -> Vec<RelevantFile> {
    let framework_hints: Vec<String> = frameworks
        .iter()
        .flat_map(|framework| split_identifier(framework))
        .collect();

    let mut scored: Vec<RelevantFile> = files
        .iter()
        .filter_map(|file| {
            let mut score = 0u32;
            let mut reasons = Vec::new();

            let parts = split_identifier(&file.name);
            let matched: Vec<&String> = tokens
                .iter()
                .filter(|token| {
                    parts
                        .iter()
                        .any(|part| part == *token || part.contains(token.as_str()))
                })
                .collect();
            if !matched.is_empty() {
                let (weak, strong): (Vec<_>, Vec<_>) = matched
                    .iter()
                    .copied()
                    .partition(|term| is_low_information_term(term));
                if !strong.is_empty() {
                    score += 5 * strong.len() as u32;
                    reasons.push(format!(
                        "Filename matches your request ({})",
                        strong
                            .iter()
                            .map(|term| term.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if !weak.is_empty() {
                    score += weak.len() as u32;
                    reasons.push(format!(
                        "Filename weakly matches low-information terms ({})",
                        weak.iter()
                            .map(|term| term.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }

            let folders: Vec<&str> = file.relative.split('/').collect();
            let parent_count = folders.len().saturating_sub(1);
            if let Some(folder) = folders
                .iter()
                .take(parent_count)
                .find(|folder| SOURCE_DIRS.contains(*folder))
            {
                score += 3;
                reasons.push(format!("Lives in the `{folder}` source folder"));
            }
            if folders
                .iter()
                .take(parent_count)
                .any(|folder| tokens.contains(&folder.to_lowercase()))
            {
                let weak = folders.iter().take(parent_count).any(|folder| {
                    let lower = folder.to_lowercase();
                    tokens.contains(&lower) && is_low_information_term(&lower)
                });
                score += if weak { 1 } else { 4 };
                reasons.push(if weak {
                    "Folder weakly matches a low-information request term".to_string()
                } else {
                    "Folder name matches your request".to_string()
                });
            }

            if let Some(reason) = structural_candidate(file, tokens) {
                score += 3;
                reasons.push(reason.to_string());
            }

            if important.contains(&file.relative) {
                score += 4;
                reasons.push("Important configuration file".to_string());
            }
            if ENTRY_POINTS.contains(&file.name.as_str()) {
                score += 3;
                reasons.push("Common entry point".to_string());
            }
            if is_test_file(&file.relative, &file.name) && !matched.is_empty() {
                score += 3;
                reasons.push("Test file covering a matching module".to_string());
            }
            if !references.is_empty() && references.contains(&file.relative.to_lowercase()) {
                score += 2;
                reasons.push("Referenced from a project configuration file".to_string());
            }
            if !framework_hints.is_empty()
                && parts.iter().any(|part| framework_hints.contains(part))
            {
                score += 2;
                reasons.push("Matches the detected framework".to_string());
            }
            if file.depth <= 1 {
                score += 1;
                reasons.push("Near the project root".to_string());
            }

            // A README or manifest matches any request. Unless the request names
            // it, rank it below real source matches; a declaration match in the
            // content pass can still pull it back up.
            if GENERIC_FILES.contains(&file.name.as_str()) && matched.is_empty() {
                score = score.saturating_sub(GENERIC_PENALTY);
                reasons.push("Generic project file — ranked below source matches".to_string());
            }

            (score > 0).then_some(RelevantFile {
                relative_path: file.relative.clone(),
                reasons,
                relevance_score: score,
                language: excerpt::language_for(&file.name).map(|name| name.to_string()),
                size_bytes: file.size,
                content_preview: None,
                content_truncated: false,
                start_line: 0,
                end_line: 0,
                warnings: Vec::new(),
            })
        })
        .collect();

    sort_by_score(&mut scored);
    scored.truncate(limits.max_relevant_files);
    scored
}

fn sort_by_score(files: &mut [RelevantFile]) {
    files.sort_by(|a, b| {
        b.relevance_score
            .cmp(&a.relevance_score)
            .then_with(|| a.relative_path.cmp(&b.relative_path))
    });
}

/// Second pass: opens only the highest-ranked files, through the guarded reader,
/// and attaches a bounded excerpt plus any declarations that match the request.
fn attach_content(
    root: &Path,
    files: &mut [RelevantFile],
    tokens: &BTreeSet<String>,
    limits: &ContextLimits,
) -> (usize, bool) {
    let mut total = 0usize;
    let mut limit_reached = false;

    for file in files.iter_mut().take(limits.max_files_with_content) {
        let text = match read_text_file(root, &file.relative_path, limits) {
            Ok(text) => text,
            Err(reason) => {
                file.warnings.push(reason);
                continue;
            }
        };

        if let Some(language) = file.language.as_deref() {
            let declarations = excerpt::declarations(
                language,
                production_source(&file.relative_path, &text),
                limits,
            );
            let matched: Vec<String> = declarations
                .iter()
                .filter(|name| {
                    let lower = name.to_lowercase();
                    tokens.iter().any(|token| lower.contains(token.as_str()))
                })
                .cloned()
                .collect();
            if !matched.is_empty() {
                let declaration_terms: BTreeSet<&String> = tokens
                    .iter()
                    .filter(|token| {
                        matched
                            .iter()
                            .any(|name| name.to_lowercase().contains(token.as_str()))
                    })
                    .collect();
                let concept_match = declaration_terms.iter().any(|term| {
                    !is_low_information_term(term) || ["settings", "page"].contains(&term.as_str())
                });
                if concept_match || declaration_terms.len() >= 2 {
                    file.relevance_score += 9;
                    file.reasons.push(format!(
                        "Declaration matches request: {}",
                        matched.join(", ")
                    ));
                } else {
                    file.relevance_score += 1;
                    file.reasons.push(format!(
                        "Declaration weakly matches a low-information term: {}",
                        matched.join(", ")
                    ));
                }
            }
        }

        for reason in structural_evidence(&file.relative_path, &text, tokens) {
            file.relevance_score += 10;
            file.reasons.push(reason.to_string());
        }
        for (weight, reason) in content_evidence(&file.relative_path, &text, tokens) {
            file.relevance_score += weight;
            file.reasons.push(reason);
        }

        let remaining = limits.max_total_context_chars.saturating_sub(total);
        // When less than a full per-file allowance is left, the combined budget
        // is what cuts the excerpt short, not the per-file ceiling.
        let bound_by_total = remaining < limits.max_excerpt_chars;
        let piece = excerpt::build(&text, tokens, limits, remaining);

        if piece.text.is_empty() {
            // Truncated with no text means the budget left no room; an empty
            // file is simply empty.
            limit_reached = limit_reached || piece.truncated;
            file.content_truncated = piece.truncated;
            file.warnings.extend(piece.warnings);
            continue;
        }

        total += piece.text.len();
        if piece.truncated && bound_by_total {
            limit_reached = true;
        }

        file.content_preview = Some(piece.text);
        file.content_truncated = piece.truncated;
        file.start_line = piece.start_line;
        file.end_line = piece.end_line;
        file.warnings.extend(piece.warnings);
    }

    if files.len() > limits.max_files_with_content {
        limit_reached = true;
    }

    (total, limit_reached)
}

fn has_strong_content_evidence(file: &RelevantFile) -> bool {
    file.reasons.iter().any(|reason| {
        reason.starts_with("Declaration matches request:")
            || reason.starts_with("Structural match:")
            || reason.starts_with("Executable source matches related request terms")
    })
}

/// A reference only counts when its source already has strong content evidence.
fn attach_strong_references(files: &mut [RelevantFile]) {
    let strong: Vec<(String, BTreeSet<String>)> = files
        .iter()
        .filter(|file| has_strong_content_evidence(file))
        .filter_map(|file| {
            file.content_preview.as_ref().map(|preview| {
                (
                    file.relative_path.clone(),
                    words(preview).into_iter().collect(),
                )
            })
        })
        .collect();

    for file in files.iter_mut() {
        if is_test_file(&file.relative_path, &file.relative_path)
            || is_fixture_file(&file.relative_path)
            || is_documentation_file(&file.relative_path)
        {
            continue;
        }
        let Some(stem) = Path::new(&file.relative_path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_lowercase())
            .filter(|stem| stem.len() >= 4)
        else {
            continue;
        };
        if let Some((source, _)) = strong.iter().find(|(source, source_words)| {
            source != &file.relative_path && source_words.contains(&stem)
        }) {
            file.relevance_score += 6;
            file.reasons
                .push(format!("Referenced by strongly relevant file `{source}`"));
        }
    }
}

/// Builds the full read-only context for a project root that has already been
/// validated and canonicalized by the caller.
pub fn build(root: &Path, prompt: &str, limits: &ContextLimits) -> ProjectContext {
    let mut state = Walk::default();
    walk(root, root, 0, &mut state, limits);

    let detection = detect::detect(root);
    let frameworks: Vec<String> = detection.framework.iter().cloned().collect();
    let tokens = prompt_tokens(prompt);
    let references = reference_text(root, &state, limits);

    let mut relevant_files = rank_by_name(
        &state.files,
        &tokens,
        &state.important,
        &frameworks,
        &references,
        limits,
    );
    let (total_context_chars, context_limit_reached) =
        attach_content(root, &mut relevant_files, &tokens, limits);
    attach_strong_references(&mut relevant_files);
    sort_by_score(&mut relevant_files);

    let (likely_build_commands, likely_test_commands) = likely_commands(root, &state, limits);
    let git = git::inspect(root, limits);

    let relevance_confidence_low = tokens.is_empty()
        || relevant_files.is_empty()
        || relevant_files
            .first()
            .map(|file| file.relevance_score)
            .unwrap_or(0)
            < 6;

    let mut context_warnings = Vec::new();
    if state.tree_truncated {
        context_warnings.push(format!(
            "The file tree is truncated: showing at most {} entries, {} levels deep.",
            limits.max_tree_entries, limits.max_tree_depth
        ));
    }
    if state.skipped_secrets > 0 {
        context_warnings.push(format!(
            "{} file(s) with secret-looking names were skipped and never read.",
            state.skipped_secrets
        ));
    }
    if state.unreadable_dirs > 0 {
        context_warnings.push(format!(
            "{} folder(s) could not be read and were skipped.",
            state.unreadable_dirs
        ));
    }
    if context_limit_reached {
        context_warnings.push(format!(
            "Context limits were reached: at most {} files are excerpted and {} characters of source are included.",
            limits.max_files_with_content, limits.max_total_context_chars
        ));
    }
    if relevance_confidence_low {
        context_warnings.push(
            "Relevant-file confidence is low: matching is deterministic and name-led, so the list may be incomplete."
                .to_string(),
        );
    }
    context_warnings.extend(git.repository_warnings.iter().cloned());
    if !likely_build_commands.is_empty() || !likely_test_commands.is_empty() {
        context_warnings.push(
            "Build and test commands are suggestions only — FlagForge AI never runs them."
                .to_string(),
        );
    }
    if detection.is_empty {
        context_warnings.push("This folder looks empty.".to_string());
    }

    ProjectContext {
        project_path: root.to_string_lossy().into_owned(),
        project_name: root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.to_string_lossy().into_owned()),
        languages: detection.languages,
        frameworks,
        git,
        important_files: state.important.iter().cloned().collect(),
        limited_file_tree: state.tree,
        tree_truncated: state.tree_truncated,
        likely_build_commands,
        likely_test_commands,
        relevant_files,
        context_warnings,
        total_entries_scanned: state.total_entries,
        is_large_project: state.total_entries > limits.large_project_entries,
        relevance_confidence_low,
        total_context_chars,
        context_limit_reached,
        limits: limits.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::time::SystemTime;

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
    }

    fn limits() -> ContextLimits {
        ContextLimits::default()
    }

    #[test]
    fn rejects_parent_directory_traversal() {
        let tmp = TempDir::new("ctx-traversal");
        write(tmp.path(), "src/app.ts", "x");

        for attempt in [
            "../outside.txt",
            "src/../../outside.txt",
            "./../etc/passwd",
            "src/../../../etc/hosts",
        ] {
            assert!(
                resolve_within(tmp.path(), attempt).is_err(),
                "traversal accepted: {attempt}"
            );
        }
    }

    #[test]
    fn rejects_absolute_paths() {
        let tmp = TempDir::new("ctx-absolute");
        assert!(resolve_within(tmp.path(), "/etc/hosts").is_err());
    }

    #[test]
    fn rejects_symlinks_that_escape_the_root() {
        let tmp = TempDir::new("ctx-symlink");
        let outside = TempDir::new("ctx-symlink-outside");
        write(outside.path(), "secret.txt", "leak");

        #[cfg(unix)]
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            tmp.path().join("link.txt"),
        )
        .unwrap();

        #[cfg(unix)]
        assert!(read_text_file(tmp.path(), "link.txt", &limits()).is_err());
    }

    #[test]
    fn excerpts_never_come_from_outside_the_project() {
        let tmp = TempDir::new("ctx-excerpt-root");
        let outside = TempDir::new("ctx-excerpt-outside");
        write(outside.path(), "settings.ts", "export const settings = 1;");
        write(tmp.path(), "src/settings.ts", "export const settings = 2;");

        #[cfg(unix)]
        std::os::unix::fs::symlink(
            outside.path().join("settings.ts"),
            tmp.path().join("linked-settings.ts"),
        )
        .unwrap();

        let context = build(tmp.path(), "update the settings value", &limits());

        for file in &context.relevant_files {
            assert!(!file.relative_path.starts_with('/'));
            assert!(!file.relative_path.contains(".."));
            if let Some(preview) = &file.content_preview {
                assert!(
                    !preview.contains("settings = 1"),
                    "content came from outside the project: {}",
                    file.relative_path
                );
            }
        }
    }

    #[test]
    fn refuses_excluded_folders() {
        let tmp = TempDir::new("ctx-excluded");
        write(tmp.path(), "node_modules/pkg/index.js", "x");
        write(tmp.path(), "target/debug/build.rs", "x");
        write(tmp.path(), ".git/config", "x");

        assert!(read_text_file(tmp.path(), "node_modules/pkg/index.js", &limits()).is_err());
        assert!(read_text_file(tmp.path(), "target/debug/build.rs", &limits()).is_err());
        assert!(read_text_file(tmp.path(), ".git/config", &limits()).is_err());
    }

    #[test]
    fn refuses_secret_files() {
        let tmp = TempDir::new("ctx-secrets");
        for name in [
            ".env",
            ".env.local",
            "aws-credentials.json",
            "service-token.txt",
            "id_rsa",
            "server.pem",
        ] {
            write(tmp.path(), name, "super-secret");
            assert!(
                read_text_file(tmp.path(), name, &limits()).is_err(),
                "secret file was readable: {name}"
            );
        }
    }

    #[test]
    fn secret_files_never_reach_an_excerpt() {
        let tmp = TempDir::new("ctx-secret-excerpt");
        write(tmp.path(), ".env", "API_TOKEN=super-secret-value");
        write(tmp.path(), "src/settings-token.ts", "const token = 'leak';");
        write(tmp.path(), "src/settings.ts", "export const settings = {};");

        let context = build(tmp.path(), "update the settings token", &limits());

        let combined: String = context
            .relevant_files
            .iter()
            .filter_map(|file| file.content_preview.clone())
            .collect();
        assert!(!combined.contains("super-secret-value"));
        assert!(!combined.contains("leak"));
        assert!(!context
            .relevant_files
            .iter()
            .any(|file| file.relative_path.contains(".env")));
    }

    #[test]
    fn refuses_binary_and_lock_files() {
        let tmp = TempDir::new("ctx-binary");
        write(tmp.path(), "logo.png", "not really a png");
        write(tmp.path(), "Cargo.lock", "[[package]]");
        write(tmp.path(), "package-lock.json", "{}");
        fs::write(tmp.path().join("data.txt"), [b'a', 0, b'b']).unwrap();

        assert!(read_text_file(tmp.path(), "logo.png", &limits()).is_err());
        assert!(read_text_file(tmp.path(), "Cargo.lock", &limits()).is_err());
        assert!(read_text_file(tmp.path(), "package-lock.json", &limits()).is_err());
        assert!(read_text_file(tmp.path(), "data.txt", &limits()).is_err());
    }

    #[test]
    fn refuses_files_over_the_size_limit() {
        let tmp = TempDir::new("ctx-size");
        let big = "a".repeat((limits().max_read_bytes + 1) as usize);
        write(tmp.path(), "big.md", &big);
        write(tmp.path(), "small.md", "fine");

        assert!(read_text_file(tmp.path(), "big.md", &limits()).is_err());
        assert!(read_text_file(tmp.path(), "small.md", &limits()).is_ok());
    }

    #[test]
    fn invalid_utf8_is_reported_instead_of_returned() {
        let tmp = TempDir::new("ctx-utf8");
        fs::write(tmp.path().join("broken.md"), [0xE2, 0x28, 0xA1]).unwrap();

        let error = read_text_file(tmp.path(), "broken.md", &limits()).unwrap_err();

        assert!(error.contains("UTF-8"));
    }

    #[test]
    fn valid_multibyte_utf8_is_read_and_excerpted() {
        let tmp = TempDir::new("ctx-utf8-ok");
        write(
            tmp.path(),
            "src/settings.ts",
            "// 設定パネル 🙂\nexport const settings = {};\n",
        );

        let context = build(tmp.path(), "update the settings panel", &limits());
        let file = context
            .relevant_files
            .iter()
            .find(|file| file.relative_path == "src/settings.ts")
            .expect("settings file");

        assert!(file
            .content_preview
            .as_deref()
            .unwrap()
            .contains("設定パネル"));
    }

    #[test]
    fn file_tree_is_truncated_and_flagged() {
        let tmp = TempDir::new("ctx-truncate");
        for i in 0..(limits().max_tree_entries + 40) {
            write(tmp.path(), &format!("file{i}.ts"), "x");
        }

        let context = build(tmp.path(), "", &limits());

        assert!(context.tree_truncated);
        assert_eq!(context.limited_file_tree.len(), limits().max_tree_entries);
        assert!(context.is_large_project);
        assert!(context
            .context_warnings
            .iter()
            .any(|warning| warning.contains("truncated")));
    }

    #[test]
    fn tree_excludes_dependency_and_secret_entries() {
        let tmp = TempDir::new("ctx-tree-excludes");
        write(tmp.path(), "src/main.rs", "fn main() {}");
        write(tmp.path(), "node_modules/pkg/index.js", "x");
        write(tmp.path(), "dist/bundle.js", "x");
        write(tmp.path(), ".env", "SECRET=1");

        let context = build(tmp.path(), "", &limits());
        let paths: Vec<&str> = context
            .limited_file_tree
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();

        assert!(paths.contains(&"src/main.rs"));
        assert!(!paths.iter().any(|path| path.starts_with("node_modules")));
        assert!(!paths.iter().any(|path| path.starts_with("dist")));
        assert!(!paths.iter().any(|path| path.contains(".env")));
    }

    #[test]
    fn relevant_files_match_the_request_with_reasons() {
        let tmp = TempDir::new("ctx-relevant");
        write(tmp.path(), "src/components/SettingsPanel.tsx", "x");
        write(tmp.path(), "src/components/Sidebar.tsx", "x");
        write(tmp.path(), "src/unrelated/parser.ts", "x");

        let context = build(
            tmp.path(),
            "add a dark mode toggle to the settings panel",
            &limits(),
        );
        let top = context.relevant_files.first().expect("a relevant file");

        assert_eq!(top.relative_path, "src/components/SettingsPanel.tsx");
        assert!(!top.reasons.is_empty());
        assert!(context.relevant_files.len() <= limits().max_relevant_files);
    }

    #[test]
    fn declarations_raise_a_files_score_and_are_explained() {
        let tmp = TempDir::new("ctx-declarations");
        write(
            tmp.path(),
            "src/panel.tsx",
            "export function SettingsToggle() { return null; }\n",
        );
        write(
            tmp.path(),
            "src/other.tsx",
            "export function Unrelated() {}\n",
        );

        let context = build(tmp.path(), "add a settings toggle", &limits());
        let panel = context
            .relevant_files
            .iter()
            .find(|file| file.relative_path == "src/panel.tsx")
            .expect("panel file");

        assert!(panel
            .reasons
            .iter()
            .any(|reason| reason.contains("Declaration matches request: SettingsToggle")));
        assert_eq!(panel.language.as_deref(), Some("TypeScript"));
    }

    #[test]
    fn entry_points_and_config_references_are_recognised() {
        let tmp = TempDir::new("ctx-signals");
        write(tmp.path(), "src/main.tsx", "// entry\n");
        write(
            tmp.path(),
            "package.json",
            r#"{"main":"src/main.tsx","dependencies":{}}"#,
        );

        let context = build(tmp.path(), "wire up the main entry", &limits());
        let main = context
            .relevant_files
            .iter()
            .find(|file| file.relative_path == "src/main.tsx")
            .expect("entry point");

        assert!(main
            .reasons
            .iter()
            .any(|reason| reason.contains("Common entry point")));
        assert!(main
            .reasons
            .iter()
            .any(|reason| reason.contains("Referenced from a project configuration file")));
    }

    #[test]
    fn only_the_top_files_are_opened_and_the_total_is_bounded() {
        let tmp = TempDir::new("ctx-content-cap");
        for i in 0..20 {
            write(
                tmp.path(),
                &format!("src/settings{i}.ts"),
                &"export const settings = 1;\n".repeat(200),
            );
        }

        let context = build(tmp.path(), "change the settings value", &limits());
        let with_content = context
            .relevant_files
            .iter()
            .filter(|file| file.content_preview.is_some())
            .count();

        assert!(with_content <= limits().max_files_with_content);
        assert!(context.total_context_chars <= limits().max_total_context_chars);
        assert!(context.context_limit_reached);
        assert!(context
            .context_warnings
            .iter()
            .any(|warning| warning.contains("Context limits were reached")));
    }

    #[test]
    fn a_tight_combined_budget_stops_adding_content() {
        let tmp = TempDir::new("ctx-total-budget");
        for i in 0..6 {
            write(
                tmp.path(),
                &format!("src/settings{i}.ts"),
                &"export const settings = 1;\n".repeat(100),
            );
        }
        let tight = ContextLimits {
            max_total_context_chars: 400,
            ..ContextLimits::default()
        };

        let context = build(tmp.path(), "change the settings value", &tight);

        assert!(context.total_context_chars <= 400);
        assert!(context.context_limit_reached);
    }

    #[test]
    fn excerpt_line_ranges_match_the_returned_text() {
        let tmp = TempDir::new("ctx-line-range");
        let source: String = (1..=40).map(|i| format!("// line {i}\n")).collect();
        write(
            tmp.path(),
            "src/settings.ts",
            &source.replace("// line 20", "export const settingsToggle = true;"),
        );

        let context = build(tmp.path(), "settingstoggle", &limits());
        let file = context
            .relevant_files
            .iter()
            .find(|file| file.relative_path == "src/settings.ts")
            .expect("settings file");
        let preview = file.content_preview.as_deref().unwrap();
        let rendered: Vec<&str> = preview.lines().collect();

        assert_eq!(file.start_line, 14);
        assert_eq!(file.end_line, file.start_line + rendered.len() - 1);
        assert!(rendered[0].trim_start().starts_with("14 |"));
    }

    #[test]
    fn unreadable_relevant_files_carry_a_warning_not_a_crash() {
        let tmp = TempDir::new("ctx-unreadable");
        fs::write(
            tmp.path().join("settings.md"),
            [0xE2, 0x28, 0xA1, b'\n', b's'],
        )
        .unwrap();

        let context = build(tmp.path(), "update the settings document", &limits());
        let file = context
            .relevant_files
            .iter()
            .find(|file| file.relative_path == "settings.md")
            .expect("settings file");

        assert!(file.content_preview.is_none());
        assert!(!file.warnings.is_empty());
    }

    #[test]
    fn relevance_confidence_is_low_without_a_prompt() {
        let tmp = TempDir::new("ctx-lowconf");
        write(tmp.path(), "src/main.rs", "x");

        let context = build(tmp.path(), "", &limits());

        assert!(context.relevance_confidence_low);
        assert!(context
            .context_warnings
            .iter()
            .any(|warning| warning.contains("confidence is low")));
    }

    #[test]
    fn detects_important_files_and_commands() {
        let tmp = TempDir::new("ctx-commands");
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts":{"build":"vite build","test":"vitest"}}"#,
        );

        let context = build(tmp.path(), "", &limits());

        assert!(context
            .important_files
            .contains(&"package.json".to_string()));
        assert!(context
            .likely_build_commands
            .contains(&"npm run build".to_string()));
        assert!(context
            .likely_test_commands
            .contains(&"npm test".to_string()));
    }

    #[test]
    fn git_status_comes_from_the_git_module() {
        let tmp = TempDir::new("ctx-git");
        write(tmp.path(), "src/main.rs", "fn main() {}");

        let context = build(tmp.path(), "", &limits());

        assert!(!context.git.is_repository);
        assert!(!context.git.has_uncommitted_changes);
        assert!(context.git.changed_files_preview.is_empty());
    }

    #[test]
    fn building_context_never_modifies_the_project() {
        let tmp = TempDir::new("ctx-readonly");
        write(tmp.path(), "src/main.rs", "fn main() {}");
        write(
            tmp.path(),
            "package.json",
            r#"{"scripts":{"build":"vite build"}}"#,
        );
        write(tmp.path(), ".env", "SECRET=1");

        let before = snapshot(tmp.path());
        let _ = build(tmp.path(), "add a settings screen", &limits());
        let after = snapshot(tmp.path());

        assert_eq!(before, after, "building context changed the project folder");
    }

    fn snapshot(root: &Path) -> Vec<(String, u64, SystemTime)> {
        fn collect(dir: &Path, root: &Path, out: &mut Vec<(String, u64, SystemTime)>) {
            let Ok(read) = fs::read_dir(dir) else { return };
            for entry in read.flatten() {
                let path = entry.path();
                let meta = entry.metadata().unwrap();
                out.push((
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    if meta.is_file() { meta.len() } else { 0 },
                    meta.modified().unwrap(),
                ));
                if meta.is_dir() {
                    collect(&path, root, out);
                }
            }
        }
        let mut out = Vec::new();
        collect(root, root, &mut out);
        out.sort();
        out
    }
}
