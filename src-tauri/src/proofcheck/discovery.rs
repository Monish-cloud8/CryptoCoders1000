//! Project Discovery: a deterministic, bounded read of a project directory
//! into a [`ProjectProfile`]. Nothing here asks a model anything — it inspects
//! manifests, config files and file extensions and reports exactly what it
//! found. The profile is what decides which ProofCheck stages, security
//! modules and agents a scan runs, so it must be honest and repeatable.
//!
//! The walk is a superset of `crate::detect`: it collects manifest *contents*
//! (dependency names) as well as file names and extensions, because the
//! security modules key off frameworks and SDKs that only appear in a
//! dependency list.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// Directories never worth walking. Mirrors `detect::SKIP_DIRS`; vendored code
/// and build output would drown the signal and blow the entry budget.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    "Pods",
    ".build",
    "vendor",
    "coverage",
    ".mypy_cache",
    ".pytest_cache",
];

const MAX_DEPTH: usize = 12;
const MAX_ENTRIES: usize = 8000;
const MAX_DIRECTORY_ENTRIES: usize = 20_000;
const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
const MAX_DISCOVERY_NOTES: usize = 200;

/// Generated Xcode outputs are often named `build-*` rather than `build`.
/// Treat those directories like the other build/vendor trees so a project
/// scan cannot mistake derived Swift sources and package-manager caches for
/// authored project files.
fn is_skipped_directory(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    SKIP_DIRS.contains(&name)
        || lower.starts_with("build-")
        || matches!(
            lower.as_str(),
            "build"
                | "deriveddata"
                | "graphify-out"
                | "intermediates.noindex"
                | "modulecache.noindex"
                | "sourcepackages"
                | "xcuserdata"
        )
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryIssue {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveryReport {
    pub entries_inspected: u32,
    pub hit_entry_limit: bool,
    #[serde(default)]
    pub ignored_paths: Vec<String>,
    #[serde(default)]
    pub skipped_paths: Vec<DiscoveryIssue>,
    #[serde(default)]
    pub errors: Vec<DiscoveryIssue>,
    #[serde(default)]
    pub malformed_manifests: Vec<String>,
}

impl DiscoveryReport {
    pub fn is_partial(&self) -> bool {
        self.hit_entry_limit
            || !self.skipped_paths.is_empty()
            || !self.errors.is_empty()
            || !self.malformed_manifests.is_empty()
    }
}

/// The kind of software the project mainly is. A coarse bucket that shapes the
/// report's language and the default runtime expectations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectType {
    WebApp,
    ApiService,
    DesktopApp,
    MobileApp,
    Library,
    Cli,
    Unknown,
}

/// The structured answer Project Discovery produces. Every field is derived
/// from a file that exists on disk; the `evidence` list records which files
/// justified the capability flags so the report can show its work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectProfile {
    #[serde(rename = "type")]
    pub project_type: ProjectType,
    pub frameworks: Vec<String>,
    pub languages: Vec<String>,
    pub package_managers: Vec<String>,
    pub has_backend: bool,
    pub has_frontend: bool,
    pub has_database: bool,
    pub has_api: bool,
    pub has_authentication: bool,
    pub has_ai: bool,
    pub has_containers: bool,
    pub has_infrastructure: bool,
    pub has_mobile: bool,
    pub is_git_repo: bool,
    pub is_empty: bool,
    /// Manifests and lockfiles found, relative to the root — the inputs a
    /// dependency scanner will read.
    pub manifests: Vec<String>,
    /// One line per capability flag that was set, naming the file that set it.
    pub evidence: Vec<String>,
    /// Machine-readable proof of discovery scope and limitations. A partial
    /// report prevents ProofCheck from presenting a clean scan as conclusive.
    #[serde(default)]
    pub discovery: DiscoveryReport,
}

impl ProjectProfile {
    /// The security modules the spec activates from the profile. Returned as
    /// stable string ids the report and the orchestrator both understand.
    pub fn security_modules(&self) -> Vec<&'static str> {
        let mut modules = vec!["owasp-top-10", "cwe-top-25"];
        if self.has_frontend || self.has_backend {
            modules.push("owasp-asvs");
        }
        if self.has_api {
            modules.push("owasp-api-top-10");
        }
        if self.has_mobile {
            modules.push("owasp-mobile-top-10");
        }
        if self.has_ai {
            modules.push("owasp-llm-top-10");
        }
        if self.has_containers || self.has_infrastructure {
            modules.push("cis-hardening");
        }
        modules
    }
}

/// Names and extensions and manifest dependency names, gathered from a bounded
/// walk. Manifest bodies are read only for the few files that declare deps.
#[derive(Default)]
struct Scan {
    names: BTreeSet<String>,
    extensions: BTreeSet<String>,
    /// Manifest paths relative to root, in discovery order.
    manifests: Vec<String>,
    /// Lowercased dependency identifiers pulled from manifests.
    deps: BTreeSet<String>,
    entries: usize,
    hit_entry_limit: bool,
    ignored_paths: Vec<String>,
    skipped_paths: Vec<DiscoveryIssue>,
    errors: Vec<DiscoveryIssue>,
    malformed_manifests: Vec<String>,
}

impl Scan {
    fn has_name(&self, names: &[&str]) -> bool {
        names.iter().any(|name| self.names.contains(*name))
    }
    fn has_ext(&self, extensions: &[&str]) -> bool {
        extensions.iter().any(|ext| self.extensions.contains(*ext))
    }
    fn has_dep(&self, needles: &[&str]) -> bool {
        needles
            .iter()
            .any(|needle| self.deps.iter().any(|dep| dep.contains(needle)))
    }
}

const MANIFEST_FILES: &[&str] = &[
    "package.json",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "Cargo.toml",
    "Cargo.lock",
    "requirements.txt",
    "pyproject.toml",
    "poetry.lock",
    "Pipfile",
    "Pipfile.lock",
    "go.mod",
    "go.sum",
    "Gemfile",
    "Gemfile.lock",
    "composer.json",
    "composer.lock",
    "Podfile",
    "Podfile.lock",
    "Package.swift",
    "build.gradle",
    "build.gradle.kts",
    "pom.xml",
];

fn walk(root: &Path, dir: &Path, depth: usize, scan: &mut Scan) {
    if scan.entries >= MAX_ENTRIES {
        scan.hit_entry_limit = true;
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            record_issue(
                &mut scan.errors,
                relative_path(root, dir),
                format!("directory could not be read: {error}"),
            );
            return;
        }
    };
    let mut successful = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                successful.push(entry);
                if successful.len() > MAX_DIRECTORY_ENTRIES {
                    record_issue(
                        &mut scan.skipped_paths,
                        relative_path(root, dir),
                        format!(
                            "directory contains more than {MAX_DIRECTORY_ENTRIES} entries; it was skipped rather than scanning an arbitrary filesystem-order subset"
                        ),
                    );
                    return;
                }
            }
            Err(error) => record_issue(
                &mut scan.errors,
                relative_path(root, dir),
                format!("a directory entry could not be read: {error}"),
            ),
        }
    }
    let remaining = MAX_ENTRIES.saturating_sub(scan.entries);
    if successful.len() > remaining {
        scan.hit_entry_limit = true;
    }
    let mut entries = successful;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries.into_iter().take(remaining) {
        if scan.entries >= MAX_ENTRIES {
            scan.hit_entry_limit = true;
            return;
        }
        scan.entries += 1;

        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(error) => {
                record_issue(
                    &mut scan.errors,
                    relative_path(root, &entry.path()),
                    format!("file type could not be determined: {error}"),
                );
                continue;
            }
        };
        if !kind.is_file() && !kind.is_dir() {
            record_issue(
                &mut scan.skipped_paths,
                relative_path(root, &entry.path()),
                if kind.is_symlink() {
                    "symbolic link was not followed to prevent repository escape".to_string()
                } else {
                    "non-regular filesystem entry was not scanned".to_string()
                },
            );
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_dir = entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false);

        if let Some(ext) = Path::new(&name).extension() {
            scan.extensions.insert(ext.to_string_lossy().to_lowercase());
        }
        scan.names.insert(name.clone());

        if !is_dir && MANIFEST_FILES.contains(&name.as_str()) {
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            if !scan.manifests.contains(&relative) {
                scan.manifests.push(relative);
            }
            read_manifest_deps(root, &name, &path, scan);
        }

        if is_dir {
            if is_skipped_directory(&name) {
                record_ignored(scan, relative_path(root, &entry.path()));
            } else if depth >= MAX_DEPTH {
                record_issue(
                    &mut scan.skipped_paths,
                    relative_path(root, &entry.path()),
                    format!("maximum discovery depth {MAX_DEPTH} reached"),
                );
            } else {
                walk(root, &entry.path(), depth + 1, scan);
            }
        }
    }
}

fn relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .trim_start_matches("./")
        .replace('\\', "/")
}

fn record_issue(target: &mut Vec<DiscoveryIssue>, path: String, reason: String) {
    if target.len() < MAX_DISCOVERY_NOTES {
        target.push(DiscoveryIssue { path, reason });
    }
}

fn record_ignored(scan: &mut Scan, path: String) {
    if scan.ignored_paths.len() < MAX_DISCOVERY_NOTES {
        scan.ignored_paths.push(path);
    }
}

/// Pulls dependency *names* out of the manifests that list them as structured
/// data. Bodies are never interpreted beyond their declared dependencies, and
/// a malformed file simply contributes nothing.
fn read_manifest_deps(root: &Path, name: &str, path: &Path, scan: &mut Scan) {
    let relative = relative_path(root, path);
    match fs::metadata(path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_MANIFEST_BYTES => {}
        Ok(meta) if meta.len() > MAX_MANIFEST_BYTES => {
            record_issue(
                &mut scan.skipped_paths,
                relative,
                format!("manifest exceeds {MAX_MANIFEST_BYTES} byte discovery limit"),
            );
            return;
        }
        Ok(_) => return,
        Err(error) => {
            record_issue(
                &mut scan.errors,
                relative,
                format!("manifest metadata could not be read: {error}"),
            );
            return;
        }
    }
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => {
            record_issue(
                &mut scan.errors,
                relative,
                format!("manifest could not be read as text: {error}"),
            );
            return;
        }
    };
    match name {
        "package.json" | "composer.json" => {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) {
                for field in [
                    "dependencies",
                    "devDependencies",
                    "peerDependencies",
                    "require",
                    "require-dev",
                ] {
                    if let Some(map) = json.get(field).and_then(|v| v.as_object()) {
                        for key in map.keys() {
                            scan.deps.insert(key.to_lowercase());
                        }
                    }
                }
            } else if scan.malformed_manifests.len() < MAX_DISCOVERY_NOTES {
                scan.malformed_manifests.push(relative);
            }
        }
        // TOML and the line-oriented manifests: no parser dependency, just
        // harvest identifier-shaped tokens from lines that name a package.
        _ => {
            for line in text.lines().take(2000) {
                let lowered = line.trim().to_lowercase();
                if lowered.is_empty() || lowered.starts_with('#') || lowered.starts_with('[') {
                    continue;
                }
                // First identifier-ish token on the line.
                let token: String = lowered
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/'))
                    .collect();
                if token.len() >= 2 {
                    scan.deps.insert(token);
                }
            }
        }
    }
}

fn detect_languages(scan: &Scan) -> Vec<String> {
    let mut languages = Vec::new();
    let mut push = |lang: &str| languages.push(lang.to_string());

    if scan.has_ext(&["ts", "tsx", "mts", "cts"]) || scan.has_name(&["tsconfig.json"]) {
        push("TypeScript");
    }
    if scan.has_ext(&["js", "jsx", "mjs", "cjs"]) || scan.has_name(&["package.json"]) {
        push("JavaScript");
    }
    if scan.has_ext(&["rs"]) || scan.has_name(&["Cargo.toml"]) {
        push("Rust");
    }
    if scan.has_ext(&["py"]) || scan.has_name(&["requirements.txt", "pyproject.toml", "setup.py"]) {
        push("Python");
    }
    if scan.has_ext(&["go"]) || scan.has_name(&["go.mod"]) {
        push("Go");
    }
    if scan.has_ext(&["rb"]) || scan.has_name(&["Gemfile"]) {
        push("Ruby");
    }
    if scan.has_ext(&["php"]) || scan.has_name(&["composer.json"]) {
        push("PHP");
    }
    if scan.has_ext(&["swift"]) || scan.has_name(&["Package.swift"]) {
        push("Swift");
    }
    if scan.has_ext(&["kt", "kts"]) {
        push("Kotlin");
    }
    if scan.has_ext(&["java"]) || scan.has_name(&["pom.xml", "build.gradle"]) {
        push("Java");
    }
    languages
}

fn detect_package_managers(scan: &Scan) -> Vec<String> {
    let mut managers = Vec::new();
    let by_file: &[(&str, &str)] = &[
        ("package-lock.json", "npm"),
        ("yarn.lock", "yarn"),
        ("pnpm-lock.yaml", "pnpm"),
        ("Cargo.toml", "cargo"),
        ("requirements.txt", "pip"),
        ("pyproject.toml", "pip"),
        ("poetry.lock", "poetry"),
        ("Pipfile", "pipenv"),
        ("go.mod", "go"),
        ("Gemfile", "bundler"),
        ("composer.json", "composer"),
        ("Podfile", "cocoapods"),
        ("Package.swift", "swiftpm"),
        ("build.gradle", "gradle"),
        ("build.gradle.kts", "gradle"),
        ("pom.xml", "maven"),
    ];
    for (file, manager) in by_file {
        if scan.names.contains(*file) && !managers.contains(&manager.to_string()) {
            managers.push((*manager).to_string());
        }
    }
    // package.json without a lockfile still implies npm as the manager.
    if scan.names.contains("package.json")
        && !managers
            .iter()
            .any(|m| m == "npm" || m == "yarn" || m == "pnpm")
    {
        managers.push("npm".to_string());
    }
    managers
}

fn detect_frameworks(scan: &Scan) -> Vec<String> {
    let mut frameworks = Vec::new();
    let add = |framework: &str, frameworks: &mut Vec<String>| {
        if !frameworks.iter().any(|f| f == framework) {
            frameworks.push(framework.to_string());
        }
    };

    let by_config: &[(&str, &str)] = &[
        ("next.config.js", "Next.js"),
        ("next.config.mjs", "Next.js"),
        ("next.config.ts", "Next.js"),
        ("nuxt.config.ts", "Nuxt"),
        ("svelte.config.js", "SvelteKit"),
        ("astro.config.mjs", "Astro"),
        ("angular.json", "Angular"),
        ("vite.config.ts", "Vite"),
        ("vite.config.js", "Vite"),
        ("manage.py", "Django"),
        ("tauri.conf.json", "Tauri"),
        ("Package.swift", "Swift Package Manager"),
        ("AndroidManifest.xml", "Android"),
        ("Info.plist", "Apple platform"),
        ("Dockerfile", "Docker"),
        ("docker-compose.yml", "Docker Compose"),
        ("docker-compose.yaml", "Docker Compose"),
    ];
    for (file, framework) in by_config {
        if scan.names.contains(*file) {
            add(framework, &mut frameworks);
        }
    }
    if scan.names.contains("src-tauri") || scan.has_dep(&["@tauri-apps/api"]) {
        add("Tauri", &mut frameworks);
    }

    let by_dep: &[(&str, &str)] = &[
        ("next", "Next.js"),
        ("nuxt", "Nuxt"),
        ("@angular/core", "Angular"),
        ("@nestjs/core", "NestJS"),
        ("svelte", "Svelte"),
        ("vue", "Vue"),
        ("react-native", "React Native"),
        ("express", "Express"),
        ("fastify", "Fastify"),
        ("koa", "Koa"),
        ("@apollo/server", "GraphQL"),
        ("graphql", "GraphQL"),
        ("react", "React"),
        ("electron", "Electron"),
        ("flask", "Flask"),
        ("fastapi", "FastAPI"),
        ("django", "Django"),
        ("rails", "Rails"),
    ];
    for (dep, framework) in by_dep {
        if scan.deps.iter().any(|d| d == dep) {
            add(framework, &mut frameworks);
        }
    }
    frameworks
}

/// The capability flags, each with the evidence that set it.
fn detect_capabilities(scan: &Scan, frameworks: &[String]) -> (Capabilities, Vec<String>) {
    let mut caps = Capabilities::default();
    let mut evidence = Vec::new();
    let has = |framework: &str| frameworks.iter().any(|f| f == framework);

    // Frontend: a browser-facing framework or plain web assets.
    if has("React")
        || has("Vue")
        || has("Svelte")
        || has("SvelteKit")
        || has("Angular")
        || has("Next.js")
        || has("Nuxt")
        || has("Astro")
        || has("Vite")
        || scan.has_ext(&["tsx", "jsx", "vue", "svelte"])
        || scan.has_name(&["index.html"])
    {
        caps.has_frontend = true;
        evidence.push("Frontend: web UI framework or browser assets present".to_string());
    }

    // Backend / API: a server framework, or server-language sources.
    if has("Express")
        || has("Fastify")
        || has("Koa")
        || has("NestJS")
        || has("Flask")
        || has("FastAPI")
        || has("Django")
        || has("Rails")
        || has("Next.js")
        || has("Nuxt")
        || scan.has_dep(&[
            "express",
            "fastify",
            "flask",
            "fastapi",
            "django",
            "gin-gonic",
            "actix",
            "axum",
        ])
        || scan.has_name(&["go.mod"])
    {
        caps.has_backend = true;
        caps.has_api = true;
        evidence.push("Backend/API: server framework or server-side sources present".to_string());
    }
    if has("GraphQL") {
        caps.has_api = true;
        evidence.push("API: GraphQL server dependency present".to_string());
    }

    // Database: an ORM/driver dependency, a schema file, or a SQLite file.
    if scan.has_dep(&[
        "prisma",
        "sequelize",
        "typeorm",
        "mongoose",
        "pg",
        "mysql",
        "sqlite3",
        "psycopg",
        "sqlalchemy",
        "supabase",
        "firebase",
        "redis",
        "knex",
        "drizzle",
    ]) || scan.has_ext(&["sql", "sqlite", "db"])
        || scan.has_name(&["schema.prisma"])
    {
        caps.has_database = true;
        evidence.push("Database: ORM/driver dependency or schema/db file present".to_string());
    }

    // Authentication: an auth library or common auth config.
    if scan.has_dep(&[
        "passport",
        "next-auth",
        "@auth/",
        "jsonwebtoken",
        "jose",
        "bcrypt",
        "argon2",
        "oauth",
        "clerk",
        "auth0",
        "firebase-auth",
        "supabase",
        "devise",
        "django-allauth",
    ]) {
        caps.has_authentication = true;
        evidence.push("Authentication: auth library dependency present".to_string());
    }

    // AI / LLM: an SDK, model API client, agent or vector-store dependency.
    if scan.has_dep(&[
        "openai",
        "@anthropic-ai/",
        "anthropic",
        "langchain",
        "llama-index",
        "llamaindex",
        "@ai-sdk/",
        "cohere",
        "google-generativeai",
        "genai",
        "transformers",
        "ollama",
        "pinecone",
        "chromadb",
        "weaviate",
        "@modelcontextprotocol/",
        "mistralai",
    ]) {
        caps.has_ai = true;
        evidence.push("AI/LLM: model SDK, agent or vector-store dependency present".to_string());
    }

    // Containers.
    if scan.has_name(&[
        "Dockerfile",
        "docker-compose.yml",
        "docker-compose.yaml",
        ".dockerignore",
    ]) {
        caps.has_containers = true;
        evidence.push("Containers: Docker configuration present".to_string());
    }

    // Infrastructure-as-code / CI / cloud.
    if scan.has_ext(&["tf", "tfvars"])
        || scan.has_name(&["Chart.yaml", "kustomization.yaml"])
        || scan.has_ext(&["hcl"])
        || scan.has_name(&[".github", ".gitlab-ci.yml", "serverless.yml"])
    {
        caps.has_infrastructure = true;
        evidence
            .push("Infrastructure: IaC, Kubernetes, or CI/CD configuration present".to_string());
    }

    // Mobile.
    if has("React Native")
        || has("Android")
        || scan.has_name(&["Podfile", "AndroidManifest.xml"])
        || scan.has_ext(&["swift", "kt"]) && scan.has_name(&["Info.plist", "build.gradle"])
    {
        caps.has_mobile = true;
        evidence.push("Mobile: iOS/Android project files present".to_string());
    }

    (caps, evidence)
}

#[derive(Default)]
struct Capabilities {
    has_frontend: bool,
    has_backend: bool,
    has_database: bool,
    has_api: bool,
    has_authentication: bool,
    has_ai: bool,
    has_containers: bool,
    has_infrastructure: bool,
    has_mobile: bool,
}

fn classify_type(caps: &Capabilities, frameworks: &[String], scan: &Scan) -> ProjectType {
    let has = |framework: &str| frameworks.iter().any(|f| f == framework);
    if caps.has_mobile {
        return ProjectType::MobileApp;
    }
    if has("Tauri") || has("Electron") {
        return ProjectType::DesktopApp;
    }
    if caps.has_frontend {
        return ProjectType::WebApp;
    }
    if caps.has_api || caps.has_backend {
        return ProjectType::ApiService;
    }
    if scan.has_name(&["Cargo.toml"]) && !scan.has_name(&["src"]) {
        return ProjectType::Library;
    }
    if scan.has_name(&["main.py", "cli.py"])
        || scan.has_dep(&["clap", "commander", "click", "argparse"])
    {
        return ProjectType::Cli;
    }
    if scan.entries == 0 {
        return ProjectType::Unknown;
    }
    ProjectType::Library
}

/// Inspects a project directory and produces its [`ProjectProfile`].
pub fn discover(root: &Path) -> ProjectProfile {
    let mut scan = Scan::default();
    walk(root, root, 0, &mut scan);

    let languages = detect_languages(&scan);
    let package_managers = detect_package_managers(&scan);
    let frameworks = detect_frameworks(&scan);
    let (caps, evidence) = detect_capabilities(&scan, &frameworks);
    let project_type = classify_type(&caps, &frameworks, &scan);
    let mut ignored_paths = scan.ignored_paths;
    ignored_paths.sort();
    ignored_paths.dedup();
    let mut skipped_paths = scan.skipped_paths;
    skipped_paths.sort_by(|a, b| a.path.cmp(&b.path).then(a.reason.cmp(&b.reason)));
    skipped_paths.dedup();
    let mut errors = scan.errors;
    errors.sort_by(|a, b| a.path.cmp(&b.path).then(a.reason.cmp(&b.reason)));
    errors.dedup();
    let mut malformed_manifests = scan.malformed_manifests;
    malformed_manifests.sort();
    malformed_manifests.dedup();
    let discovery = DiscoveryReport {
        entries_inspected: scan.entries.min(u32::MAX as usize) as u32,
        hit_entry_limit: scan.hit_entry_limit,
        ignored_paths,
        skipped_paths,
        errors,
        malformed_manifests,
    };

    ProjectProfile {
        project_type,
        frameworks,
        languages,
        package_managers,
        has_backend: caps.has_backend,
        has_frontend: caps.has_frontend,
        has_database: caps.has_database,
        has_api: caps.has_api,
        has_authentication: caps.has_authentication,
        has_ai: caps.has_ai,
        has_containers: caps.has_containers,
        has_infrastructure: caps.has_infrastructure,
        has_mobile: caps.has_mobile,
        is_git_repo: root.join(".git").is_dir(),
        is_empty: scan.entries == 0,
        manifests: scan.manifests,
        evidence,
        discovery,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn touch(dir: &Path, name: &str, body: &str) {
        if let Some(parent) = Path::new(name).parent() {
            fs::create_dir_all(dir.join(parent)).unwrap();
        }
        fs::write(dir.join(name), body).unwrap();
    }

    #[test]
    fn empty_directory_is_empty_and_unknown() {
        let tmp = TempDir::new("disc-empty");
        let profile = discover(tmp.path());
        assert!(profile.is_empty);
        assert_eq!(profile.project_type, ProjectType::Unknown);
        assert!(profile.frameworks.is_empty());
    }

    #[test]
    fn tauri_react_desktop_app_profile() {
        let tmp = TempDir::new("disc-tauri");
        touch(
            tmp.path(),
            "package.json",
            r#"{"dependencies":{"react":"19","@tauri-apps/api":"2","@anthropic-ai/sdk":"1"}}"#,
        );
        touch(tmp.path(), "src-tauri/tauri.conf.json", "{}");
        touch(
            tmp.path(),
            "src-tauri/Cargo.toml",
            "[package]\nname = \"app\"",
        );
        touch(tmp.path(), "src/App.tsx", "export const App = () => null;");

        let profile = discover(tmp.path());
        assert_eq!(profile.project_type, ProjectType::DesktopApp);
        assert!(profile.frameworks.iter().any(|f| f == "Tauri"));
        assert!(profile.frameworks.iter().any(|f| f == "React"));
        assert!(profile.languages.iter().any(|l| l == "TypeScript"));
        assert!(profile.languages.iter().any(|l| l == "Rust"));
        assert!(profile.has_frontend);
        assert!(profile.has_ai, "anthropic sdk should flag AI");
        assert!(profile.package_managers.iter().any(|m| m == "npm"));
        assert!(profile.package_managers.iter().any(|m| m == "cargo"));
    }

    #[test]
    fn express_postgres_api_flags_backend_db_auth() {
        let tmp = TempDir::new("disc-api");
        touch(
            tmp.path(),
            "package.json",
            r#"{"dependencies":{"express":"4","pg":"8","jsonwebtoken":"9"}}"#,
        );
        touch(tmp.path(), "index.js", "require('express')");

        let profile = discover(tmp.path());
        assert_eq!(profile.project_type, ProjectType::ApiService);
        assert!(profile.has_backend);
        assert!(profile.has_api);
        assert!(profile.has_database);
        assert!(profile.has_authentication);
        // AI not present.
        assert!(!profile.has_ai);
        let modules = profile.security_modules();
        assert!(modules.contains(&"owasp-api-top-10"));
        assert!(!modules.contains(&"owasp-llm-top-10"));
    }

    #[test]
    fn ai_project_activates_llm_module() {
        let tmp = TempDir::new("disc-ai");
        touch(
            tmp.path(),
            "requirements.txt",
            "openai==1.2.0\nlangchain==0.1.0\nflask==3.0.0\n",
        );
        touch(tmp.path(), "app.py", "import openai");

        let profile = discover(tmp.path());
        assert!(profile.has_ai);
        assert!(profile.has_backend);
        assert!(profile.languages.iter().any(|l| l == "Python"));
        assert!(profile.security_modules().contains(&"owasp-llm-top-10"));
    }

    #[test]
    fn docker_and_terraform_flag_infra() {
        let tmp = TempDir::new("disc-infra");
        touch(tmp.path(), "Dockerfile", "FROM node:20");
        touch(tmp.path(), "main.tf", "resource \"aws_s3_bucket\" \"b\" {}");
        let profile = discover(tmp.path());
        assert!(profile.has_containers);
        assert!(profile.has_infrastructure);
        assert!(profile.security_modules().contains(&"cis-hardening"));
    }

    #[test]
    fn manifests_are_recorded_for_scanners() {
        let tmp = TempDir::new("disc-manifests");
        touch(tmp.path(), "package.json", "{}");
        touch(tmp.path(), "package-lock.json", "{}");
        touch(tmp.path(), "Cargo.lock", "");
        let profile = discover(tmp.path());
        assert!(profile.manifests.iter().any(|m| m == "package.json"));
        assert!(profile.manifests.iter().any(|m| m == "package-lock.json"));
        assert!(profile.manifests.iter().any(|m| m == "Cargo.lock"));
    }

    #[test]
    fn malformed_package_json_does_not_panic() {
        let tmp = TempDir::new("disc-badjson");
        touch(tmp.path(), "package.json", "{ not json ");
        let profile = discover(tmp.path());
        // Still detected as a JS project by the manifest name.
        assert!(profile.languages.iter().any(|l| l == "JavaScript"));
        assert!(profile.discovery.is_partial());
        assert_eq!(profile.discovery.malformed_manifests, vec!["package.json"]);
    }

    #[test]
    fn skips_node_modules() {
        let tmp = TempDir::new("disc-skip");
        touch(tmp.path(), "node_modules/evil/Cargo.toml", "[package]");
        touch(tmp.path(), "package.json", "{}");
        let profile = discover(tmp.path());
        assert!(!profile.languages.iter().any(|l| l == "Rust"));
        assert!(profile
            .discovery
            .ignored_paths
            .iter()
            .any(|path| path == "node_modules"));
        assert!(!profile.discovery.is_partial());
    }

    #[test]
    fn depth_limit_is_reported_as_partial_instead_of_silently_clean() {
        let tmp = TempDir::new("disc-depth");
        let mut nested = String::new();
        for index in 0..=MAX_DEPTH + 1 {
            if !nested.is_empty() {
                nested.push('/');
            }
            nested.push_str(&format!("d{index}"));
        }
        touch(
            tmp.path(),
            &format!("{nested}/deep.ts"),
            "export const x = 1;",
        );
        let profile = discover(tmp.path());
        assert!(profile.discovery.is_partial());
        assert!(profile
            .discovery
            .skipped_paths
            .iter()
            .any(|issue| issue.reason.contains("maximum discovery depth")));
    }

    #[test]
    fn generated_xcode_build_directories_do_not_pollute_discovery() {
        let tmp = TempDir::new("disc-xcode-builds");
        touch(tmp.path(), "ProofstackMobile/App.swift", "struct App {}");
        touch(
            tmp.path(),
            "build-device-final2/SourcePackages/checkouts/demo/package.json",
            r#"{"dependencies":{"react":"19"}}"#,
        );
        touch(
            tmp.path(),
            "build-device-final2/SourcePackages/checkouts/demo/package-lock.json",
            "{}",
        );
        touch(
            tmp.path(),
            "build-device-final2/SourcePackages/checkouts/demo/pnpm-lock.yaml",
            "lockfileVersion: 9",
        );
        touch(tmp.path(), "graphify-out/graph.json", "{\"nodes\":[]}");

        let profile = discover(tmp.path());
        assert!(profile.languages.iter().any(|language| language == "Swift"));
        assert!(profile.manifests.is_empty());
        assert!(profile.package_managers.is_empty());
        assert!(!profile.discovery.hit_entry_limit);
        assert!(profile
            .discovery
            .ignored_paths
            .iter()
            .any(|path| path == "build-device-final2"));
        assert!(profile
            .discovery
            .ignored_paths
            .iter()
            .any(|path| path == "graphify-out"));
    }
}
