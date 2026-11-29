//! The controlled tool layer: the only way the autonomous investigation can
//! touch the outside world.
//!
//! Reasoning agents never get unrestricted system access. Instead the loop
//! exposes a fixed set of capabilities — read files, search code, list
//! directories, run builds/tests, probe an authorized local target — and every
//! call is validated against a [`ToolScope`] before it executes. The scope is
//! enforced here in the backend, never only in the model prompt.
//!
//! The rules are hard:
//! - paths must resolve inside the selected project directory,
//! - HTTP probes may only target the authorized local target (host/port), not
//!   arbitrary hosts discovered on the network,
//! - no destructive actions, no deletion, no writes to source,
//! - every tool call is recorded to the audit log.
//!
//! This module owns the pure validation (what may run) and the audit record.
//! The actual execution lives in the host (`lib.rs`), which is what keeps the
//! validation unit-testable without a filesystem.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A local runtime target the user has authorized. Only this host/port may be
/// probed. `None` means "no runtime testing is permitted" — the loop then
/// relies on static evidence only and says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizedTarget {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl AuthorizedTarget {
    pub fn origin(&self) -> String {
        format!("{}://{}:{}", self.scheme, self.host, self.port)
    }

    /// Runtime testing is deliberately limited to a local development target.
    /// The user still has to explicitly provide this target; this check only
    /// prevents a project scan from becoming a network scanner.
    pub fn is_local(&self) -> bool {
        self.scheme.eq_ignore_ascii_case("http")
            && (self.host.eq_ignore_ascii_case("localhost")
                || self.host == "127.0.0.1"
                || self.host == "[::1]"
                || self.host == "::1")
            && self.port > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeTargetCandidate {
    pub command: String,
    pub source: String,
    pub reason: String,
    #[serde(default)]
    pub suggested_port: Option<u16>,
}

/// Bounded, read-only runtime discovery. It only reports commands found in
/// project metadata; it never starts them. Starting a target remains an
/// explicit user-authorized action at the host boundary.
pub fn discover_runtime_candidates(files: &[(String, String)]) -> Vec<RuntimeTargetCandidate> {
    let mut candidates = Vec::new();
    let mut add = |candidate: RuntimeTargetCandidate| {
        if candidates.iter().all(|existing: &RuntimeTargetCandidate| {
            existing.command != candidate.command || existing.source != candidate.source
        }) && candidates.len() < 20
        {
            candidates.push(candidate);
        }
    };

    for (path, contents) in files {
        let lower_path = path.to_ascii_lowercase();
        if lower_path.ends_with("package.json") {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(contents) {
                if let Some(scripts) = json.get("scripts").and_then(|value| value.as_object()) {
                    for script in ["dev", "start", "preview"] {
                        if let Some(command) = scripts.get(script).and_then(|value| value.as_str())
                        {
                            add(RuntimeTargetCandidate {
                                command: format!("npm run {script}"),
                                source: path.clone(),
                                reason: format!(
                                    "package.json defines the `{script}` script: {command}"
                                ),
                                suggested_port: suggested_port(command),
                            });
                        }
                    }
                }
            }
        } else if lower_path.ends_with("cargo.toml") {
            add(RuntimeTargetCandidate {
                command: "cargo run".into(),
                source: path.clone(),
                reason: "Cargo manifest can define a local development binary".into(),
                suggested_port: None,
            });
        } else if lower_path.ends_with("readme")
            || lower_path.ends_with("readme.md")
            || lower_path.ends_with("dockerfile")
            || lower_path.contains("docker-compose")
        {
            let lower = contents.to_ascii_lowercase();
            for (needle, command, port) in [
                ("npm run dev", "npm run dev", Some(3000)),
                ("npm run start", "npm run start", Some(3000)),
                ("next dev", "next dev", Some(3000)),
                ("vite", "vite", Some(5173)),
                ("cargo run", "cargo run", None),
            ] {
                if lower.contains(needle) {
                    add(RuntimeTargetCandidate {
                        command: command.into(),
                        source: path.clone(),
                        reason: format!("{path} documents `{command}`"),
                        suggested_port: port,
                    });
                }
            }
        }
    }
    candidates
}

fn suggested_port(command: &str) -> Option<u16> {
    let lower = command.to_ascii_lowercase();
    for marker in ["--port ", "-p ", "port="] {
        if let Some(value) = lower
            .split_once(marker)
            .and_then(|(_, rest)| rest.split_whitespace().next())
        {
            if let Ok(port) = value
                .trim_matches(|character: char| !character.is_ascii_digit())
                .parse()
            {
                return Some(port);
            }
        }
    }
    if lower.contains("vite") {
        Some(5173)
    } else {
        Some(3000)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeResponse {
    pub method: String,
    pub path: String,
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub elapsed_ms: u64,
}

/// Execute one bounded request against the exact user-authorized local origin.
/// This is the production runtime boundary used by LiveScanHost and the
/// integration test below; callers still decide which harmless routes to
/// exercise and no redirects/cookies/credentials are followed implicitly.
pub fn request_authorized_local(
    target: &AuthorizedTarget,
    method: &str,
    path: &str,
) -> Result<RuntimeResponse, String> {
    if !target.is_local() {
        return Err("runtime target is not an authorized local HTTP origin".into());
    }
    let relative = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if relative.chars().any(char::is_control) || relative.len() > 512 {
        return Err("runtime path is invalid or too long".into());
    }
    let url = format!("{}{relative}", target.origin());
    let scope = ToolScope {
        project_root: PathBuf::new(),
        authorized_target: Some(target.clone()),
    };
    if !scope.url_in_scope(&url) {
        return Err("runtime request escaped the authorized origin".into());
    }
    let method = reqwest::Method::from_bytes(method.as_bytes())
        .map_err(|_| "runtime method is invalid".to_string())?;
    let method_label = method.to_string();
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(2))
        .timeout(std::time::Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| format!("could not create runtime client: {error}"))?;
    let started = std::time::Instant::now();
    let response = client
        .request(method, &url)
        .send()
        .map_err(|error| format!("runtime request failed: {error}"))?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .take(24)
        .map(|(name, value)| {
            (
                name.to_string(),
                value
                    .to_str()
                    .unwrap_or("<non-utf8>")
                    .chars()
                    .take(300)
                    .collect(),
            )
        })
        .collect();
    use std::io::Read;
    let mut bytes = Vec::new();
    response
        .take(64 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read runtime response: {error}"))?;
    Ok(RuntimeResponse {
        method: method_label,
        path: relative,
        status,
        headers,
        body: String::from_utf8_lossy(&bytes)
            .chars()
            .take(64 * 1024)
            .collect(),
        elapsed_ms: started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
    })
}

/// The boundary every tool call is checked against.
#[derive(Debug, Clone)]
pub struct ToolScope {
    /// The canonical project root. No tool may touch anything outside it.
    pub project_root: PathBuf,
    /// The authorized runtime target, if the user configured one.
    pub authorized_target: Option<AuthorizedTarget>,
}

/// What a tool is allowed to do. Read-only by construction — there is no
/// "write", "delete", or "execute arbitrary command" in this list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolKind {
    ReadFile,
    SearchCode,
    ListDirectory,
    InspectManifest,
    InspectRoute,
    InspectConfiguration,
    RunBuild,
    RunTest,
    StartLocalTarget,
    StopLocalTarget,
    SendAuthorizedLocalRequest,
    CollectLogs,
    RecordEvidence,
}

impl ToolKind {
    pub fn label(self) -> &'static str {
        match self {
            ToolKind::ReadFile => "read_file",
            ToolKind::SearchCode => "search_code",
            ToolKind::ListDirectory => "list_directory",
            ToolKind::InspectManifest => "inspect_manifest",
            ToolKind::InspectRoute => "inspect_route",
            ToolKind::InspectConfiguration => "inspect_configuration",
            ToolKind::RunBuild => "run_build",
            ToolKind::RunTest => "run_test",
            ToolKind::StartLocalTarget => "start_local_target",
            ToolKind::StopLocalTarget => "stop_local_target",
            ToolKind::SendAuthorizedLocalRequest => "send_authorized_local_request",
            ToolKind::CollectLogs => "collect_logs",
            ToolKind::RecordEvidence => "record_evidence",
        }
    }
}

/// One tool call, before execution. The host executes it only if
/// [`ToolScope::allows`] says it is within the boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub tool: ToolKind,
    /// Tool-specific argument, e.g. a path or a search pattern.
    #[serde(default)]
    pub argument: String,
    pub at: u64,
}

/// The result of a tool call, for the audit log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallRecord {
    pub tool: String,
    pub argument: String,
    pub allowed: bool,
    pub ok: bool,
    /// Bounded output or error, redacted.
    pub detail: String,
    pub at: u64,
}

impl ToolScope {
    /// Whether a tool call is inside the authorized boundary. This is the one
    /// gate every tool goes through; a `false` here means the call is refused
    /// and recorded, never silently executed.
    pub fn allows(&self, call: &ToolCall) -> bool {
        match call.tool {
            ToolKind::ReadFile | ToolKind::ListDirectory => self.path_in_scope(&call.argument),
            // Search is scoped by the host running it inside the project dir;
            // the argument is a pattern, not a path, so nothing to escape.
            ToolKind::SearchCode
            | ToolKind::InspectManifest
            | ToolKind::InspectRoute
            | ToolKind::InspectConfiguration => true,
            ToolKind::RunBuild | ToolKind::RunTest => true,
            // Runtime lifecycle calls are gated on an authorized target. A
            // request must also name that exact origin; possession of a target
            // alone must never authorize an arbitrary URL.
            ToolKind::StartLocalTarget | ToolKind::StopLocalTarget => {
                self.authorized_target.is_some()
            }
            ToolKind::SendAuthorizedLocalRequest => {
                self.authorized_target.is_some()
                    && !call.argument.chars().any(char::is_control)
                    && self.url_in_scope(&call.argument)
            }
            ToolKind::CollectLogs | ToolKind::RecordEvidence => true,
        }
    }

    /// Whether a path resolves inside the project root. Canonicalizes both
    /// sides so `..` and symlink tricks cannot escape. A path that cannot be
    /// resolved is refused — refusing is always safe.
    pub fn path_in_scope(&self, claimed: &str) -> bool {
        if claimed.is_empty() || claimed.chars().any(char::is_control) {
            return false;
        }
        let candidate = Path::new(claimed);
        // Absolute paths must be inside the root; relative paths are resolved
        // against the root before checking.
        let resolved = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.project_root.join(candidate)
        };
        let Ok(real_root) = canonicalize_for_scope(&self.project_root) else {
            return false;
        };
        let Ok(real_candidate) = canonicalize_for_scope(&resolved) else {
            return false;
        };
        real_candidate.starts_with(&real_root)
    }

    /// Whether a URL is inside the authorized runtime target's origin. This is
    /// what stops the engine from probing arbitrary hosts on the network.
    pub fn url_in_scope(&self, url: &str) -> bool {
        let Some(target) = &self.authorized_target else {
            return false;
        };
        if url.is_empty() || url.chars().any(char::is_control) {
            return false;
        }
        let Ok(parsed) = tauri::Url::parse(url) else {
            return false;
        };
        let Some(host) = parsed.host_str() else {
            return false;
        };
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
        {
            return false;
        }
        let scheme_ok = parsed.scheme().eq_ignore_ascii_case(&target.scheme);
        // The target is an exact authorization, not a general loopback
        // allowance. `localhost` and `127.0.0.1` may resolve to the same
        // machine, but accepting either here would let a probe silently move
        // outside the host the user authorized.
        let host_ok = host.eq_ignore_ascii_case(&target.host);
        let port_ok = match parsed.port() {
            Some(port) => port == target.port,
            None => {
                // Default ports match only when the target uses them.
                (target.scheme == "http" && target.port == 80)
                    || (target.scheme == "https" && target.port == 443)
            }
        };
        scheme_ok && host_ok && port_ok
    }
}

/// Resolves existing paths through symlinks, and uses lexical resolution for
/// paths that do not exist yet. This preserves safe reads of a not-yet-created
/// in-scope path while refusing an existing symlink that points outside the
/// selected project.
fn canonicalize_for_scope(path: &Path) -> Result<PathBuf, ()> {
    if path.exists() {
        return std::fs::canonicalize(path).map_err(|_| ());
    }

    // Resolve the nearest existing ancestor before appending missing
    // components. Canonicalizing only the complete path misses this escape:
    // `project/link-to-outside/new-file`, where the final path does not exist
    // yet but `link-to-outside` is an outside symlink.
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            return Err(());
        };
        missing.push(name.to_os_string());
        existing = existing.parent().ok_or(())?.to_path_buf();
    }
    let mut resolved = std::fs::canonicalize(existing).map_err(|_| ())?;
    for component in missing.iter().rev() {
        resolved.push(component);
    }
    Ok(resolved)
}

/* --- the audit log --- */

/// The audit trail of every tool call the investigation made. The UI and the
/// final report can show exactly what the engine did, and a review can verify
/// nothing escaped the boundary.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolAuditLog {
    pub calls: Vec<ToolCallRecord>,
}

impl ToolAuditLog {
    pub fn record(&mut self, call: &ToolCall, allowed: bool, ok: bool, detail: &str) {
        if self.calls.len() >= MAX_TOOL_LOG {
            return;
        }
        self.calls.push(ToolCallRecord {
            tool: call.tool.label().to_string(),
            argument: crate::credentials::redact(&bound(&call.argument)),
            allowed,
            ok,
            detail: crate::credentials::redact(&bound(detail)),
            at: call.at,
        });
    }

    pub fn refused(&self) -> usize {
        self.calls.iter().filter(|c| !c.allowed).count()
    }

    pub fn executed(&self) -> usize {
        self.calls.iter().filter(|c| c.allowed && c.ok).count()
    }
}

const MAX_TOOL_LOG: usize = 400;

fn bound(text: &str) -> String {
    text.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::fs;

    fn scope() -> (TempDir, ToolScope) {
        let tmp = TempDir::new("tools-scope");
        let root = tmp.path().to_path_buf();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/app.ts"), "export {}").unwrap();
        let scope = ToolScope {
            project_root: root,
            authorized_target: Some(AuthorizedTarget {
                scheme: "http".into(),
                host: "127.0.0.1".into(),
                port: 3000,
            }),
        };
        (tmp, scope)
    }

    #[test]
    fn relative_paths_inside_root_are_allowed() {
        let (_tmp, scope) = scope();
        let call = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "src/app.ts".into(),
            at: 1,
        };
        assert!(scope.allows(&call));
    }

    #[test]
    fn absolute_paths_outside_root_are_refused() {
        let (_tmp, scope) = scope();
        let call = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "/etc/passwd".into(),
            at: 1,
        };
        assert!(!scope.allows(&call));
    }

    #[test]
    fn traversal_cannot_escape_the_root() {
        let (_tmp, scope) = scope();
        for evil in ["../secret.txt", "src/../../etc/passwd", "..", "src/../.."] {
            let call = ToolCall {
                tool: ToolKind::ReadFile,
                argument: evil.into(),
                at: 1,
            };
            assert!(
                !scope.allows(&call),
                "path {evil:?} must not escape the project root"
            );
        }
        // `src/..` resolves back to the root itself — that stays in scope.
        let back_to_root = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "src/..".into(),
            at: 1,
        };
        assert!(scope.allows(&back_to_root));
    }

    #[test]
    fn symlinks_do_not_escape() {
        let (tmp, scope) = scope();
        let outside = TempDir::new("tools-outside");
        fs::write(outside.path().join("secret.txt"), "secret").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("secret.txt"),
                tmp.path().join("src/link.txt"),
            )
            .unwrap();
            assert!(!scope.allows(&ToolCall {
                tool: ToolKind::ReadFile,
                argument: "src/link.txt".into(),
                at: 1,
            }));
            fs::create_dir_all(outside.path().join("nested")).unwrap();
            std::os::unix::fs::symlink(
                outside.path().join("nested"),
                tmp.path().join("src/link-dir"),
            )
            .unwrap();
            assert!(!scope.allows(&ToolCall {
                tool: ToolKind::ReadFile,
                argument: "src/link-dir/new.txt".into(),
                at: 1,
            }));
        }
        let traversal = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "src/../../outside".into(),
            at: 1,
        };
        assert!(!scope.allows(&traversal));
    }

    #[test]
    fn urls_are_limited_to_the_authorized_target() {
        let (_tmp, scope) = scope();
        let ok = ToolCall {
            tool: ToolKind::SendAuthorizedLocalRequest,
            argument: "http://127.0.0.1:3000/api/health".into(),
            at: 1,
        };
        assert!(scope.allows(&ok));
        assert!(scope.url_in_scope(&ok.argument));

        // Same port, different host — including another loopback spelling —
        // is refused.
        let other_host = "http://192.168.1.1:3000/api".to_string();
        assert!(!scope.url_in_scope(&other_host));
        let alternate_loopback = "http://localhost:3000/api".to_string();
        assert!(!scope.url_in_scope(&alternate_loopback));
        // Same host, different port → refused.
        let other_port = "http://127.0.0.1:8080/api".to_string();
        assert!(!scope.url_in_scope(&other_port));
        // Different scheme → refused.
        let other_scheme = "https://127.0.0.1:3000/api".to_string();
        assert!(!scope.url_in_scope(&other_scheme));

        // URL authority tricks and request control characters are refused at
        // the shared tool boundary, not only by individual callers.
        let credentials = ToolCall {
            tool: ToolKind::SendAuthorizedLocalRequest,
            argument: "http://user:pass@127.0.0.1:3000/api".into(),
            at: 1,
        };
        assert!(!scope.allows(&credentials));
        let fragment = ToolCall {
            tool: ToolKind::SendAuthorizedLocalRequest,
            argument: "http://127.0.0.1:3000/api#fragment".into(),
            at: 1,
        };
        assert!(!scope.allows(&fragment));
        let control = ToolCall {
            tool: ToolKind::SendAuthorizedLocalRequest,
            argument: "http://127.0.0.1:3000/api\r\nX-Injected: true".into(),
            at: 1,
        };
        assert!(!scope.allows(&control));
    }

    #[test]
    fn runtime_request_hits_a_real_controlled_loopback_fixture() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind fixture server");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept fixture request");
            let mut request = [0u8; 2048];
            let read = stream.read(&mut request).expect("read fixture request");
            let request = String::from_utf8_lossy(&request[..read]);
            assert!(request.starts_with("GET /api/admin/delete HTTP/1.1"));
            let body = "controlled-forbidden";
            let response = format!(
                "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nX-Fixture: true\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream
                .write_all(response.as_bytes())
                .expect("write fixture response");
        });

        let response = request_authorized_local(
            &AuthorizedTarget {
                scheme: "http".into(),
                host: "127.0.0.1".into(),
                port,
            },
            "GET",
            "/api/admin/delete",
        )
        .expect("real runtime response");
        server.join().unwrap();
        assert_eq!(response.status, 403);
        assert_eq!(response.path, "/api/admin/delete");
        assert!(response.body.contains("controlled-forbidden"));
        assert!(response
            .headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("x-fixture") && value == "true"));
    }

    #[test]
    fn no_authorized_target_means_no_runtime_tools() {
        let (_tmp, scope) = {
            let tmp = TempDir::new("tools-no-target");
            fs::create_dir_all(tmp.path().join("src")).unwrap();
            fs::write(tmp.path().join("src/app.ts"), "export {}").unwrap();
            let scope = ToolScope {
                project_root: tmp.path().to_path_buf(),
                authorized_target: None,
            };
            (tmp, scope)
        };
        let call = ToolCall {
            tool: ToolKind::SendAuthorizedLocalRequest,
            argument: "http://127.0.0.1:3000/".into(),
            at: 1,
        };
        assert!(!scope.allows(&call));
        // Read-only tools still work without a runtime target.
        let read = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "src/app.ts".into(),
            at: 1,
        };
        assert!(scope.allows(&read));
    }

    #[test]
    fn runtime_discovery_reports_candidates_without_executing_them() {
        let candidates = discover_runtime_candidates(&[
            (
                "package.json".into(),
                r#"{"scripts":{"dev":"vite --port 4173","test":"vitest"}}"#.into(),
            ),
            (
                "README.md".into(),
                "Run `npm run dev` locally; FlagForge AI must not start it.".into(),
            ),
        ]);
        let dev = candidates
            .iter()
            .find(|candidate| candidate.command == "npm run dev")
            .expect("dev candidate");
        assert_eq!(dev.suggested_port, Some(4173));
        assert!(candidates
            .iter()
            .all(|candidate| !candidate.command.contains("test")));
    }

    #[test]
    fn audit_log_records_refused_calls() {
        let (_tmp, scope) = scope();
        let mut log = ToolAuditLog::default();
        let ok = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "src/app.ts".into(),
            at: 1,
        };
        let evil = ToolCall {
            tool: ToolKind::ReadFile,
            argument: "/etc/passwd".into(),
            at: 2,
        };
        log.record(&ok, scope.allows(&ok), true, "ok");
        log.record(&evil, scope.allows(&evil), false, "refused");
        assert_eq!(log.executed(), 1);
        assert_eq!(log.refused(), 1);
    }

    #[test]
    fn list_directory_is_scope_checked() {
        let (_tmp, scope) = scope();
        let ok = ToolCall {
            tool: ToolKind::ListDirectory,
            argument: "src".into(),
            at: 1,
        };
        assert!(scope.allows(&ok));
        let evil = ToolCall {
            tool: ToolKind::ListDirectory,
            argument: "..".into(),
            at: 1,
        };
        assert!(!scope.allows(&evil));
    }
}
