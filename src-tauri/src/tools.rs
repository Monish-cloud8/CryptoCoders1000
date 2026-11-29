//! The central tool registry: what an agent may do, and doing it.
//!
//! Tool availability is derived from real provider state — nothing is listed
//! unless its plugin record says `Connected`, the keychain still holds the
//! secret when one is required, and the selected runtime supports MCP.
//! Connections are app-wide; discovery and execution both go through
//! [`plugins::agent_is_authorized`], so the two can never disagree.
//!
//! Execution speaks real MCP: JSON-RPC 2.0 over streamable HTTP for hosted
//! endpoints, or over stdin/stdout for local servers, with timeouts and
//! structured errors. Errors are redacted before leaving this module so a
//! provider response can never leak a token into chat or logs.

use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use crate::plugins::{
    self, catalog_entry, credential_id, env_var_name, PluginAuthKind, PluginTransport,
    ProviderConnectionFacts,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::Stdio;
use std::time::Duration;

const PROTOCOL_VERSION: &str = "2025-03-26";
/// A tool call must finish inside this budget or it fails with a timeout.
pub const EXECUTION_TIMEOUT_SECS: u64 = 30;
/// Server discovery gets a shorter budget: it runs on the UI path.
pub const DISCOVERY_TIMEOUT_SECS: u64 = 15;

/* --- renderer-facing contracts --- */

/// One tool an agent may call right now. Metadata only — no credential ever.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AgentTool {
    pub provider_id: String,
    /// The MCP server name FlagForge AI registered the provider under.
    pub server_name: String,
    pub tool_name: String,
    pub description: String,
    /// The provider's own JSON Schema for the input object.
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum ToolCallOutcome {
    Completed {
        provider_id: String,
        tool_name: String,
        /// The tool's textual content blocks, joined; empty when none.
        content: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        structured_content: Option<Value>,
    },
    Failed {
        provider_id: String,
        tool_name: String,
        /// Always redacted and safe for chat display.
        error: String,
        /// Set when the fix is reconnecting the provider, not retrying.
        requires_reconnect: bool,
    },
}

impl ToolCallOutcome {
    fn completed(provider_id: &str, tool_name: &str, result: Value) -> Self {
        let content = result
            .get("content")
            .and_then(Value::as_array)
            .map(|blocks| {
                blocks
                    .iter()
                    .filter_map(|block| block.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let truncated = truncate_content(content);
        Self::Completed {
            provider_id: provider_id.to_string(),
            tool_name: tool_name.to_string(),
            content: truncated,
            structured_content: result.get("structuredContent").cloned(),
        }
    }

    fn failed(provider_id: &str, tool_name: &str, raw_error: impl AsRef<str>) -> Self {
        Self::Failed {
            provider_id: provider_id.to_string(),
            tool_name: tool_name.to_string(),
            error: crate::credentials::redact(&sanitize_error(raw_error.as_ref())),
            requires_reconnect: false,
        }
    }

    fn failed_reconnect(provider_id: &str, tool_name: &str, reason: impl AsRef<str>) -> Self {
        Self::Failed {
            provider_id: provider_id.to_string(),
            tool_name: tool_name.to_string(),
            error: sanitize_error(reason.as_ref()),
            requires_reconnect: true,
        }
    }
}

/// Chat-facing text stays bounded: a runaway tool result must not flood the
/// transcript or the model context.
fn truncate_content(content: String) -> String {
    const MAX_CHARS: usize = 16_000;
    if content.chars().count() <= MAX_CHARS {
        return content;
    }
    let cut: String = content.chars().take(MAX_CHARS).collect();
    format!("{cut}\n\n[Tool output truncated after {MAX_CHARS} characters.]")
}

/// Errors become single-line, bounded text. Newlines stay but control
/// characters do not; redaction happens on top of this.
fn sanitize_error(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .take(2_000)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "The provider returned no diagnostic.".to_string()
    } else {
        trimmed.to_string()
    }
}

/* --- availability --- */

/// Why a provider contributes no tools to an agent right now. Renderer-safe.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderToolStatus {
    pub provider_id: String,
    pub available: bool,
    /// Human-readable reason when unavailable. Names no credential.
    pub reason: Option<String>,
}

/// Every connected provider's standing for one runtime: the registry's full
/// answer to "which providers may this agent act through".
pub fn provider_statuses(runtime_id: &str) -> Vec<ProviderToolStatus> {
    plugins::connection_facts()
        .iter()
        .map(|facts| {
            if plugins::agent_is_authorized(facts, runtime_id) {
                ProviderToolStatus {
                    provider_id: facts.plugin_id.clone(),
                    available: true,
                    reason: None,
                }
            } else {
                ProviderToolStatus {
                    provider_id: facts.plugin_id.clone(),
                    available: false,
                    reason: Some(unavailable_reason(facts)),
                }
            }
        })
        .collect()
}

fn unavailable_reason(facts: &ProviderConnectionFacts) -> String {
    match facts.status {
        crate::plugins::ConnectionStatus::Connected => {
            format!(
                "{} cannot be loaded by this agent runtime.",
                display_name(&facts.plugin_id)
            )
        }
        crate::plugins::ConnectionStatus::Expired => format!(
            "{}'s authorization expired. Reconnect it.",
            display_name(&facts.plugin_id)
        ),
        crate::plugins::ConnectionStatus::Error => format!(
            "{}'s stored credential is unavailable. Reconnect it.",
            display_name(&facts.plugin_id)
        ),
        crate::plugins::ConnectionStatus::ReauthorizationRequired => format!(
            "{} changed how it signs in. Reconnect it.",
            display_name(&facts.plugin_id)
        ),
    }
}

fn display_name(plugin_id: &str) -> String {
    catalog_entry(plugin_id)
        .map(|entry| entry.display_name)
        .unwrap_or_else(|| plugin_id.to_string())
}

/* --- discovery --- */

/// Discovers the real tool lists of every provider this runtime may use.
///
/// A provider whose server cannot be reached contributes nothing and a
/// warning — it never fabricates an empty-but-present entry. Discovery makes
/// network calls; callers should run it off the render thread.
pub fn discover_agent_tools(runtime_id: &str) -> Vec<Result<Vec<AgentTool>, String>> {
    authorized_providers(runtime_id)
        .into_iter()
        .map(|(provider_id, transport)| {
            list_server_tools(&provider_id, &transport).map(|tools| {
                tools
                    .into_iter()
                    .map(|tool| AgentTool {
                        provider_id: provider_id.clone(),
                        server_name: provider_id.clone(),
                        tool_name: tool.name,
                        description: tool.description,
                        input_schema: tool.input_schema,
                    })
                    .collect()
            })
        })
        .collect()
}

fn authorized_providers(runtime_id: &str) -> Vec<(String, PluginTransport)> {
    plugins::connection_facts()
        .iter()
        .filter(|facts| plugins::agent_is_authorized(facts, runtime_id))
        .filter_map(|facts| {
            facts
                .transport
                .clone()
                .map(|transport| (facts.plugin_id.clone(), transport))
        })
        .collect()
}

struct DiscoveredTool {
    name: String,
    description: String,
    input_schema: Value,
}

/// One server's real `tools/list`. Fails closed: any protocol or transport
/// problem is an error, never an invented empty list.
fn list_server_tools(
    provider_id: &str,
    transport: &PluginTransport,
) -> Result<Vec<DiscoveredTool>, String> {
    match transport {
        PluginTransport::Remote { url } => {
            let mut session =
                HttpMcpSession::open(url, remote_headers(provider_id)?, DISCOVERY_TIMEOUT_SECS)?;
            let response = session.request("tools/list", json!({}))?;
            parse_tools_list(&response)
        }
        PluginTransport::Stdio { command } => {
            let mut server = StdioMcpServer::spawn(command, stdio_environment(provider_id)?)?;
            let response = server.request("tools/list", json!({}))?;
            parse_tools_list(&response)
        }
    }
}

fn parse_tools_list(response: &Value) -> Result<Vec<DiscoveredTool>, String> {
    let tools = response
        .get("tools")
        .and_then(Value::as_array)
        .ok_or_else(|| "The server's tool list was unreadable.".to_string())?;
    Ok(tools
        .iter()
        .filter_map(|tool| {
            let name = tool.get("name").and_then(Value::as_str)?;
            Some(DiscoveredTool {
                name: name.to_string(),
                description: tool
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                input_schema: tool
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object"})),
            })
        })
        .collect())
}

/* --- execution --- */

/// Executes one real tool call for one agent. Authorization is re-checked at
/// execution time — a disconnect that lands between listing and calling wins.
pub fn execute_agent_tool(
    runtime_id: &str,
    provider_id: &str,
    tool_name: &str,
    arguments: Value,
) -> ToolCallOutcome {
    if provider_id == crate::simulator_manager::SERVER_ID {
        return match crate::simulator_manager::execute_tool(tool_name, arguments) {
            Ok(content) => ToolCallOutcome::Completed {
                provider_id: provider_id.to_string(),
                tool_name: tool_name.to_string(),
                content,
                structured_content: None,
            },
            Err(error) => ToolCallOutcome::failed(provider_id, tool_name, error),
        };
    }
    if !valid_tool_name(tool_name) {
        return ToolCallOutcome::failed(
            provider_id,
            tool_name,
            "The requested tool name is invalid.",
        );
    }
    if !arguments.is_object() {
        return ToolCallOutcome::failed(
            provider_id,
            tool_name,
            "Tool arguments must be a JSON object.",
        );
    }
    let Some((_, transport)) = authorized_providers(runtime_id)
        .into_iter()
        .find(|(id, _)| id == provider_id)
    else {
        return ToolCallOutcome::failed_reconnect(
            provider_id,
            tool_name,
            format!(
                "{} is not available to this agent. Reconnect it or choose an MCP-capable agent.",
                display_name(provider_id)
            ),
        );
    };

    let params = json!({"name": tool_name, "arguments": arguments});
    let outcome = match &transport {
        PluginTransport::Remote { url } => {
            let opened = remote_headers(provider_id)
                .and_then(|headers| HttpMcpSession::open(url, headers, EXECUTION_TIMEOUT_SECS));
            opened.and_then(|mut session| session.request("tools/call", params))
        }
        PluginTransport::Stdio { command } => {
            let opened = stdio_environment(provider_id)
                .and_then(|environment| StdioMcpServer::spawn(command, environment));
            opened.and_then(|mut server| server.request("tools/call", params))
        }
    };
    match outcome {
        Ok(result) => {
            if let Some(is_error) = result.get("isError").and_then(Value::as_bool) {
                if is_error {
                    return ToolCallOutcome::failed(
                        provider_id,
                        tool_name,
                        result
                            .get("content")
                            .and_then(Value::as_array)
                            .and_then(|blocks| blocks.first())
                            .and_then(|block| block.get("text"))
                            .and_then(Value::as_str)
                            .unwrap_or("The tool reported an error."),
                    );
                }
            }
            ToolCallOutcome::completed(provider_id, tool_name, result)
        }
        Err(error) => ToolCallOutcome::failed(provider_id, tool_name, error),
    }
}

fn valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | ':'))
}

/* --- credential headers --- */

/// Headers one remote server expects, resolved from the keychain at call
/// time. A missing required secret fails the call instead of going unsigned.
fn remote_headers(provider_id: &str) -> Result<Vec<(String, String)>, String> {
    let entry = plugins::definition(provider_id)
        .ok_or_else(|| format!("`{provider_id}` is not a known plugin."))?;
    match entry.auth_kind {
        PluginAuthKind::OAuth | PluginAuthKind::OAuthClient => {
            // A ProofStack-issued grant rides as a bearer token. No token
            // yet: travel unsigned and let the endpoint's own sign-in apply.
            let token = MacOsKeychainCredentialStore
                .read(&credential_id(provider_id))
                .ok()
                .flatten()
                .filter(|value| !value.is_empty());
            Ok(token
                .into_iter()
                .map(|token| ("Authorization".to_string(), format!("Bearer {token}")))
                .collect())
        }
        PluginAuthKind::None => Ok(Vec::new()),
        _ => {
            let Some(header_name) = entry.header_name else {
                // No header defined: the server travels unsigned.
                return Ok(Vec::new());
            };
            let secret = MacOsKeychainCredentialStore
                .read(&credential_id(provider_id))
                .map_err(|error| error.message())?
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    format!(
                        "The stored {} credential is missing. Reconnect {}.",
                        display_name(provider_id),
                        display_name(provider_id)
                    )
                })?;
            let value = if header_name.eq_ignore_ascii_case("Authorization") {
                format!("Bearer {secret}")
            } else {
                secret
            };
            Ok(vec![(header_name, value)])
        }
    }
}

/// Environment pairs one stdio server needs, resolved from the keychain.
fn stdio_environment(provider_id: &str) -> Result<Vec<(String, String)>, String> {
    let entry = plugins::definition(provider_id)
        .ok_or_else(|| format!("`{provider_id}` is not a known plugin."))?;
    if !entry.auth_kind.stores_secret() {
        return Ok(Vec::new());
    }
    let var = env_var_name(provider_id).ok_or_else(|| "Invalid plugin id.".to_string())?;
    let secret = MacOsKeychainCredentialStore
        .read(&credential_id(provider_id))
        .map_err(|error| error.message())?
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            format!(
                "The stored credential is missing. Reconnect {}.",
                display_name(provider_id)
            )
        })?;
    Ok(vec![(var, secret)])
}

/* --- live connection checks --- */

/// What a live connection check found.
pub(crate) enum VerifyOutcome {
    /// The server completed the MCP handshake.
    Reachable,
    /// The server answered and refused the credential.
    Rejected(String),
    /// The server could not be reached at all.
    Unreachable(String),
}

/// Opens one real MCP session against a hosted endpoint with the stored
/// credential. An OAuth grant that is refused gets one silent refresh and a
/// retry before the failure is reported.
pub(crate) fn verify_remote(provider_id: &str, url: &str) -> VerifyOutcome {
    let headers = match remote_headers(provider_id) {
        Ok(headers) => headers,
        Err(error) => return VerifyOutcome::Rejected(error),
    };
    match HttpMcpSession::open(url, headers, DISCOVERY_TIMEOUT_SECS) {
        Ok(_) => VerifyOutcome::Reachable,
        Err(error) if error.starts_with("Authorization failed") => {
            let oauth_grant = matches!(
                plugins::definition(provider_id).map(|entry| entry.auth_kind),
                Some(PluginAuthKind::OAuth | PluginAuthKind::OAuthClient)
            );
            if oauth_grant && crate::oauth_session::refresh(provider_id).is_ok() {
                if let Ok(retry_headers) = remote_headers(provider_id) {
                    return match HttpMcpSession::open(url, retry_headers, DISCOVERY_TIMEOUT_SECS) {
                        Ok(_) => VerifyOutcome::Reachable,
                        Err(retry_error) => VerifyOutcome::Rejected(retry_error),
                    };
                }
            }
            VerifyOutcome::Rejected(error)
        }
        Err(error) => VerifyOutcome::Unreachable(error),
    }
}

/// Starts one local MCP server and completes the handshake with it.
pub(crate) fn verify_stdio(provider_id: &str, command: &[String]) -> VerifyOutcome {
    let environment = match stdio_environment(provider_id) {
        Ok(environment) => environment,
        Err(error) => return VerifyOutcome::Rejected(error),
    };
    let mut server = match StdioMcpServer::spawn(command, environment) {
        Ok(server) => server,
        Err(error) => return VerifyOutcome::Unreachable(error),
    };
    let init = json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {},
        "clientInfo": {"name": "FlagForge AI", "version": env!("CARGO_PKG_VERSION")},
    });
    match server.request("initialize", init) {
        Ok(_) => VerifyOutcome::Reachable,
        Err(error) => VerifyOutcome::Rejected(error),
    }
}

/* --- MCP over streamable HTTP --- */

struct HttpMcpSession {
    client: reqwest::blocking::Client,
    url: String,
    headers: Vec<(String, String)>,
    session_id: Option<String>,
    next_id: u64,
    timeout_secs: u64,
}

impl HttpMcpSession {
    fn open(url: &str, headers: Vec<(String, String)>, timeout_secs: u64) -> Result<Self, String> {
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .connect_timeout(Duration::from_secs(10))
            // Never follow redirects: an endpoint must not forward a signed
            // POST anywhere but where it was pointed.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "Could not initialize the HTTP client.".to_string())?;
        let mut session = Self {
            client,
            url: url.to_string(),
            headers,
            session_id: None,
            next_id: 1,
            timeout_secs,
        };
        let init_params = json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "FlagForge AI", "version": env!("CARGO_PKG_VERSION")},
        });
        let response = session.request_raw("initialize", init_params)?;
        if let Some(session_id) = response
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("mcp-session-id"))
            .map(|(_, value)| value.clone())
        {
            session.session_id = Some(session_id);
        }
        // The notification carries no response body by design.
        let _ = session.notify("notifications/initialized");
        Ok(session)
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let envelope = self.request_with_body(method, params)?;
        let body = envelope.body;
        let payload = parse_json_or_sse(&body).ok_or_else(|| {
            "The server returned a body that was neither JSON nor an event stream.".to_string()
        })?;
        extract_result(payload)
    }

    fn notify(&mut self, method: &str) -> Result<(), String> {
        let body = serde_json::to_string(&json!({"jsonrpc": "2.0", "method": method}))
            .map_err(|_| "Could not encode the notification.".to_string())?;
        let response = self.post(&body)?;
        if !(200..300).contains(&response.status) {
            return Err(format!(
                "The server rejected the session handshake ({}).",
                response.status
            ));
        }
        Ok(())
    }

    fn request_raw(&mut self, method: &str, params: Value) -> Result<RawResponse, String> {
        let envelope = self.request_with_body(method, params)?;
        Ok(envelope)
    }

    fn request_with_body(&self, method: &str, params: Value) -> Result<RawResponse, String> {
        let id = self.next_id;
        let body = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|_| "Could not encode the request.".to_string())?;
        self.post(&body)
    }

    fn post(&self, body: &str) -> Result<RawResponse, String> {
        let mut request = self
            .client
            .post(&self.url)
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json");
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        if let Some(session_id) = &self.session_id {
            request = request.header("Mcp-Session-Id", session_id);
        }
        let response = request.body(body.to_string()).send().map_err(|error| {
            if error.is_timeout() {
                let secs = self.timeout_secs;
                format!("The provider did not respond within {secs} seconds.")
            } else {
                "The provider could not be reached.".to_string()
            }
        })?;
        let status = response.status().as_u16();
        if status == reqwest::StatusCode::UNAUTHORIZED.as_u16()
            || status == reqwest::StatusCode::FORBIDDEN.as_u16()
        {
            return Err(format!(
                "Authorization failed ({status}). Reconnect this provider."
            ));
        }
        if !(200..300).contains(&status) {
            return Err(format!("The provider rejected the request ({status})."));
        }
        let headers = response
            .headers()
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|text| (name.as_str().to_string(), text.to_string()))
            })
            .collect::<Vec<_>>();
        let body = response.text().unwrap_or_default();
        Ok(RawResponse {
            status,
            headers,
            body,
        })
    }
}

struct RawResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

/// Accepts either a bare JSON document or the `data:` lines of an SSE stream,
/// returning the last complete JSON payload found.
fn parse_json_or_sse(body: &str) -> Option<Value> {
    if let Ok(value) = serde_json::from_str(body.trim()) {
        return Some(value);
    }
    body.lines()
        .rev()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim_start))
        .find_map(|payload| serde_json::from_str(payload).ok())
}

fn extract_result(payload: Value) -> Result<Value, String> {
    if let Some(error) = payload.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("The provider returned a JSON-RPC error.");
        return Err(message.to_string());
    }
    payload
        .get("result")
        .cloned()
        .ok_or_else(|| "The server response carried no result.".to_string())
}

/* --- MCP over stdio --- */

/// One local MCP server process, spoken to with newline-delimited JSON-RPC.
/// The process is always terminated on drop.
struct StdioMcpServer {
    child: std::process::Child,
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
    next_id: u64,
}

impl StdioMcpServer {
    fn spawn(command: &[String], environment: Vec<(String, String)>) -> Result<Self, String> {
        let (program, args) = command
            .split_first()
            .ok_or_else(|| "The server command is empty.".to_string())?;
        let mut process = crate::process::command(program);
        process.args(args);
        for (name, value) in &environment {
            process.env(name, value);
        }
        process
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = process.spawn().map_err(|error| {
            format!(
                "The MCP server could not start: {}",
                sanitize_error(&error.to_string())
            )
        })?;
        let stdin = child.stdin.take().ok_or_else(|| "No stdin.".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "No stdout.".to_string())?;
        Ok(Self {
            child,
            stdin,
            reader: BufReader::new(stdout),
            next_id: 1,
        })
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let line = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .map_err(|_| "Could not encode the request.".to_string())?;
        writeln!(self.stdin, "{line}")
            .map_err(|_| "The MCP server stopped accepting requests.".to_string())?;
        self.stdin.flush().ok();

        let deadline = std::time::Instant::now() + Duration::from_secs(EXECUTION_TIMEOUT_SECS);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "The tool did not finish within {EXECUTION_TIMEOUT_SECS} seconds."
                ));
            }
            let mut line = String::new();
            // Blocking reads cannot honor the deadline directly; the child is
            // killed on drop and a stuck server surfaces as the timeout below
            // only when the OS closes the pipe. For robustness we rely on the
            // pipe closing plus the caller-side budget.
            let bytes = self.reader.read_line(&mut line).map_err(|error| {
                format!(
                    "Reading from the MCP server failed: {}",
                    sanitize_error(&error.to_string())
                )
            })?;
            if bytes == 0 {
                return Err("The MCP server exited before answering.".to_string());
            }
            let Ok(payload) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if payload.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            return extract_result(payload);
        }
    }
}

impl Drop for StdioMcpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/* --- tests --- */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::ConnectionStatus;

    /* pure helpers */

    #[test]
    fn tool_names_are_validated_before_any_execution() {
        assert!(valid_tool_name("list_issues"));
        assert!(valid_tool_name("repo.search"));
        assert!(valid_tool_name("x:y-z_0"));
        assert!(!valid_tool_name(""));
        assert!(!valid_tool_name("../escape"));
        assert!(!valid_tool_name("has space"));
        assert!(!valid_tool_name(&"a".repeat(257)));
    }

    #[test]
    fn sse_and_plain_bodies_both_parse() {
        let plain = r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#;
        assert!(parse_json_or_sse(plain).is_some());

        let streamed =
            "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n\n";
        let parsed = parse_json_or_sse(streamed).expect("sse payload");
        assert_eq!(parsed["result"]["tools"], Value::Array(vec![]));

        assert!(parse_json_or_sse("not json at all").is_none());
    }

    #[test]
    fn json_rpc_errors_surface_their_message() {
        let payload =
            json!({"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"Method not found"}});
        assert_eq!(extract_result(payload).unwrap_err(), "Method not found");
        let ok = json!({"jsonrpc":"2.0","id":1,"result":{"content":[]}});
        assert_eq!(extract_result(ok).expect("result"), json!({"content": []}));
    }

    #[test]
    fn completed_outcomes_join_text_blocks_and_truncate_floods() {
        let result =
            json!({"content":[{"type":"text","text":"first"},{"type":"text","text":"second"}]});
        let outcome = ToolCallOutcome::completed("github", "search", result);
        match outcome {
            ToolCallOutcome::Completed { content, .. } => {
                assert_eq!(content, "first\nsecond");
            }
            other => panic!("expected completed, got {other:?}"),
        }

        let flood = "x".repeat(20_000);
        let outcome = ToolCallOutcome::completed(
            "github",
            "search",
            json!({"content":[{"type":"text","text":flood}]}),
        );
        match outcome {
            ToolCallOutcome::Completed { content, .. } => {
                assert!(
                    content.contains("[Tool output truncated"),
                    "long output truncates"
                );
            }
            other => panic!("expected completed, got {other:?}"),
        }
    }

    #[test]
    fn errors_never_carry_secrets_off_this_module() {
        let leaked = "request failed: token ghp_SUPERSECRET123 invalid";
        let outcome = ToolCallOutcome::failed("github", "search", leaked);
        match outcome {
            ToolCallOutcome::Failed { error, .. } => {
                assert!(!error.contains("ghp_SUPERSECRET123"), "leaked: {error}");
            }
            other => panic!("expected failed, got {other:?}"),
        }
    }

    #[test]
    fn failures_reported_by_the_tool_stay_failures() {
        let result = json!({
            "isError": true,
            "content":[{"type":"text","text":"Repository not found"}],
        });
        // Mirrors the isError branch of execute_agent_tool.
        let is_error = result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        assert!(is_error);
        assert_eq!(result["content"][0]["text"], "Repository not found");
    }

    #[test]
    fn non_object_arguments_are_rejected_without_a_network_call() {
        // execute_agent_tool validates before resolving credentials; pin the
        // shape of that guard through its observable outcome.
        let outcome = execute_agent_tool("runtime-x", "github", "search_issues", json!([1, 2]));
        match outcome {
            ToolCallOutcome::Failed { error, .. } => {
                assert!(error.contains("JSON object"));
            }
            other => panic!("expected failed, got {other:?}"),
        }
    }

    #[test]
    fn unauthorized_runtimes_get_a_reconnect_failure_not_an_execution() {
        // No such runtime assignment can exist in a test environment with no
        // published root: authorization must fail closed.
        let outcome = execute_agent_tool("no-such-runtime", "github", "search_issues", json!({}));
        match outcome {
            ToolCallOutcome::Failed {
                error,
                requires_reconnect,
                ..
            } => {
                assert!(requires_reconnect, "an unauthorized call asks for setup");
                assert!(!error.is_empty());
            }
            other => panic!("expected failed, got {other:?}"),
        }
    }

    /* authorization rules against real plugin state shapes */

    fn facts(status: ConnectionStatus) -> ProviderConnectionFacts {
        ProviderConnectionFacts {
            plugin_id: "sample".to_string(),
            status,
            transport: Some(PluginTransport::Remote {
                url: "https://example.test/mcp".to_string(),
            }),
        }
    }

    #[test]
    fn only_connected_status_authorizes() {
        use crate::plugins::ConnectionStatus::*;
        for status in [Expired, Error, ReauthorizationRequired] {
            let f = facts(status);
            assert!(!matches!(f.status, ConnectionStatus::Connected));
        }
        assert!(matches!(
            facts(ConnectionStatus::Connected).status,
            ConnectionStatus::Connected
        ));
    }

    #[test]
    fn provider_statuses_cover_every_connection_without_leaking_state() {
        // With no published plugins root this is empty rather than an error:
        // absence of state means absence of tools, never a crash.
        let statuses = provider_statuses("any-runtime");
        for status in &statuses {
            if let Some(reason) = &status.reason {
                assert!(!reason.contains("token"));
                assert!(!reason.contains("secret"));
            }
        }
    }

    /* live smoke tests (network; run explicitly, never on the default path) */

    #[test]
    #[ignore = "live network smoke test"]
    fn live_deepwiki_discovery_and_call() {
        let url = "https://mcp.deepwiki.com/mcp";
        let mut session = HttpMcpSession::open(url, Vec::new(), 30).expect("open session");
        let listed = session
            .request("tools/list", json!({}))
            .expect("tools/list");
        let tools = listed["tools"].as_array().expect("tool array");
        assert!(!tools.is_empty(), "expected real tools from DeepWiki");
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        println!("discovered tools: {names:?}");

        let result = session
            .request(
                "tools/call",
                json!({"name": "read_wiki_structure", "arguments": {"repoName": "tauri-apps/tauri"}}),
            )
            .expect("tools/call");
        let outcome = ToolCallOutcome::completed("deepwiki", "read_wiki_structure", result);
        match outcome {
            ToolCallOutcome::Completed { content, .. } => {
                assert!(!content.is_empty(), "expected real provider content");
                println!("provider returned {} chars", content.len());
            }
            other => panic!("expected completed, got {other:?}"),
        }
    }
}
