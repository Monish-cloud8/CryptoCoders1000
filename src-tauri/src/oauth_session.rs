//! The ProofStack-owned OAuth lifecycle for provider connections.
//!
//! One pending authorization may exist at a time per provider. Its state and
//! PKCE verifier live only in native memory; a loopback listener captures the
//! provider's redirect, validates it against the registered redirect URI,
//! exchanges the code at the token endpoint, and stores both tokens in the OS
//! keychain under the plugin credential namespace — so tool execution and MCP
//! launch injection resolve them exactly like any pasted secret.
//!
//! Configuration comes from `PROOFSTACK_OAUTH_<PROVIDER>_*` environment
//! variables when they exist; otherwise it is discovered from the
//! provider's own MCP endpoint (`mcp_oauth`): metadata discovery plus
//! dynamic client registration. A provider that publishes no metadata
//! reports `UNVERIFIED — CONFIGURATION REQUIRED` rather than guessing.
//!
//! Nothing here logs or serializes codes, tokens, or client secrets.

use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use crate::oauth::{
    self, AuthorizationRequestView, OAuthError, PendingAuthorization, ProviderOAuthConfig, TokenSet,
};
use crate::plugins;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// What the renderer may observe about an OAuth flow. No secret fields.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum OAuthFlowStatus {
    /// A request is pending; open this URL to authorize.
    Pending {
        provider_id: String,
        authorization_url: String,
        expires_at: u64,
    },
    /// The exchange completed. Metadata only.
    Completed {
        provider_id: String,
        account_label: Option<String>,
        expires_at: Option<u64>,
        scopes: Vec<String>,
    },
    Failed {
        provider_id: String,
        error: String,
    },
}

struct FlowState {
    pending: Option<PendingAuthorization>,
    config: Option<Arc<ProviderOAuthConfig>>,
    result: Option<OAuthFlowStatus>,
}

static FLOW: Mutex<Option<FlowState>> = Mutex::new(None);
static LISTENER_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Temporary diagnostics for the loopback callback listener. Appends one line
/// per lifecycle event so a failed browser redirect can be traced after the
/// fact. Remove once the connection-refused issue is confirmed fixed.
fn debug_log(message: &str) {
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/tmp/proofstack-oauth.log")
    {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or(0);
        let thread = std::thread::current();
        let thread_name = thread.name().unwrap_or("?");
        // One buffer + one write so concurrent threads don't interleave lines.
        let line = format!("[{timestamp}][{thread_name}] {message}\n");
        let _ = file.write_all(line.as_bytes());
    }
}

fn with_flow<T>(operation: impl FnOnce(&mut FlowState) -> T) -> T {
    let mut guard = FLOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut state = guard.take().unwrap_or(FlowState {
        pending: None,
        config: None,
        result: None,
    });
    let outcome = operation(&mut state);
    *guard = Some(state);
    outcome
}

/// One provider's OAuth configuration: explicit environment overrides win,
/// else what the provider's own MCP endpoint publishes through metadata
/// discovery and dynamic client registration (`mcp_oauth`).
fn resolve_provider_config(provider_id: &str) -> Result<ProviderOAuthConfig, String> {
    ProviderOAuthConfig::from_env(provider_id)
        .or_else(|_| crate::mcp_oauth::resolve_config(provider_id))
        .map_err(|error| error.message())
}

/// Begins one authorization: resolves configuration, builds the URL, and
/// starts the loopback listener that will complete the flow.
pub fn start(provider_id: &str) -> Result<AuthorizationRequestView, String> {
    debug_log(&format!(
        "start({provider_id}) ENTER current_generation={}",
        LISTENER_GENERATION.load(Ordering::SeqCst)
    ));
    debug_log(&format!("start({provider_id}) CONFIG_RESOLVE_START"));
    let config = resolve_provider_config(provider_id)?;
    debug_log(&format!("start({provider_id}) CONFIG_RESOLVE_DONE"));
    let pending = oauth::begin_authorization(&config, oauth::now_seconds())
        .map_err(|error| error.message())?;
    let view = pending.view();

    // Only one flow at a time: starting again supersedes any previous one.
    let generation = LISTENER_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let listener_port = loopback_port(&config.redirect_uri)
        .ok_or_else(|| "The redirect URI must be a loopback http:// address.".to_string())?;
    let listener_redirect_uri = config.redirect_uri.clone();
    with_flow(|state| {
        state.pending = Some(pending);
        state.config = Some(Arc::new(config));
        state.result = None;
    });

    std::thread::Builder::new()
        .name("oauth-callback-listener".to_string())
        .spawn(move || run_listener(generation, listener_port, listener_redirect_uri))
        .map_err(|_| "Could not start the OAuth callback listener.".to_string())?;

    debug_log(&format!(
        "start({provider_id}) generation={generation} port={listener_port} redirect_uri={} listener=spawned",
        config_redirect_uri_for_log(&view)
    ));
    Ok(view)
}

/// The pending view carries the authorization URL; the redirect URI is the
/// same host:port, so log the URL's origin for correlation.
fn config_redirect_uri_for_log(view: &AuthorizationRequestView) -> String {
    reqwest::Url::parse(&view.authorization_url)
        .ok()
        .and_then(|url| {
            url.query_pairs()
                .find(|(key, _)| key == "redirect_uri")
                .map(|(_, value)| value.into_owned())
        })
        .unwrap_or_else(|| "<none>".to_string())
}

fn loopback_port(redirect_uri: &str) -> Option<u16> {
    let url = reqwest::Url::parse(redirect_uri).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    if !oauth_is_loopback(host) {
        return None;
    }
    url.port()
}

fn oauth_is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host == "::1" || host.starts_with("127.")
}

/// The listener thread. Binds once per generation and serves until its flow
/// is completed, cancelled, or superseded — then exits.
fn run_listener(generation: u64, port: u16, redirect_uri: String) {
    let listener = match std::net::TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            debug_log(&format!(
                "run_listener gen={generation} port={port} bound local_addr={:?}",
                listener.local_addr()
            ));
            listener
        }
        Err(error) => {
            debug_log(&format!(
                "run_listener gen={generation} port={port} BIND_FAILED error={error}"
            ));
            with_flow(|state| {
                if state.pending.is_some() {
                    state.result = Some(OAuthFlowStatus::Failed {
                        provider_id: state
                            .pending
                            .as_ref()
                            .map(|pending| pending.provider_id.clone())
                            .unwrap_or_default(),
                        error: format!(
                            "The local callback port {port} could not be opened. Close the app using it and reconnect."
                        ),
                    });
                    state.pending = None;
                }
            });
            return;
        }
    };

    // Bound the wait to the pending request's lifetime plus margin.
    let deadline = std::time::Instant::now()
        + std::time::Duration::from_secs(oauth::DEFAULT_AUTHORIZATION_TTL_SECS + 60);
    listener
        .set_nonblocking(true)
        .expect("listener nonblocking");
    while std::time::Instant::now() < deadline {
        let current_generation = LISTENER_GENERATION.load(Ordering::SeqCst);
        if current_generation != generation {
            debug_log(&format!(
                "run_listener gen={generation} port={port} EXIT superseded current_generation={current_generation}"
            ));
            return; // superseded or cancelled
        }
        match listener.accept() {
            Ok((stream, address)) => {
                debug_log(&format!(
                    "run_listener gen={generation} port={port} ACCEPTED peer={address}"
                ));
                handle_connection(stream, &redirect_uri, generation);
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(error) => {
                debug_log(&format!(
                    "run_listener gen={generation} port={port} EXIT accept_error={error}"
                ));
                return;
            }
        }
        // A finished flow ends the listener.
        let done = with_flow(|state| state.pending.is_none());
        if done {
            debug_log(&format!(
                "run_listener gen={generation} port={port} EXIT flow_done"
            ));
            return;
        }
    }
    debug_log(&format!(
        "run_listener gen={generation} port={port} EXIT deadline_reached"
    ));
}

/// Reads one browser GET, validates the callback, queues the token exchange,
/// and immediately answers with a small page the user can close.
fn handle_connection(mut stream: std::net::TcpStream, redirect_uri: &str, generation: u64) {
    use std::io::Read as _;
    let mut buffer = [0u8; 4096];
    let read = stream.read(&mut buffer).unwrap_or(0);
    let request = String::from_utf8_lossy(&buffer[..read]);
    let request_line = request.lines().next().unwrap_or_default();
    // e.g. GET /oauth/callback?code=...&state=... HTTP/1.1
    let target = request_line.split_whitespace().nth(1).unwrap_or_default();
    let callback_url = callback_url_from_target(redirect_uri, target);

    let (status, body) = match callback_url
        .and_then(|url| complete_with_callback_url(&url, generation))
    {
        Ok(status) => (
            "200 OK",
            match status {
                OAuthFlowStatus::Pending { .. } => {
                    "<html><body><h2>Authorization received</h2><p>FlagForge AI is finishing the connection. You can close this window and return to the app.</p></body></html>".to_string()
                }
                OAuthFlowStatus::Completed { .. } => {
                    "<html><body><h2>Connected</h2><p>You can close this window and return to FlagForge AI.</p></body></html>".to_string()
                }
                other => format!(
                    "<html><body><h2>Connection problem</h2><p>{}</p></body></html>",
                    match other {
                        OAuthFlowStatus::Failed { error, .. } => error,
                        _ => "Unexpected state.".to_string(),
                    }
                ),
            },
        ),
        Err(error) => (
            "400 Bad Request",
            format!(
                "<html><body><h2>Connection problem</h2><p>{error}</p></body></html>"
            ),
        ),
    };
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    use std::io::Write as _;
    let _ = stream.write_all(response.as_bytes());
}

fn callback_url_from_target(redirect_uri: &str, target: &str) -> Result<String, String> {
    let base = reqwest::Url::parse(redirect_uri)
        .map_err(|_| "The registered callback URI is invalid.".to_string())?;
    base.join(target)
        .map(String::from)
        .map_err(|_| "The browser returned an invalid callback URI.".to_string())
}

/// Validates a callback against the pending request and moves the slower token
/// exchange, keychain storage, and connection record onto a worker thread.
pub fn complete_with_callback_url(
    callback_url: &str,
    generation: u64,
) -> Result<OAuthFlowStatus, String> {
    debug_log(&format!(
        "complete_with_callback_url url={}",
        callback_url.split('?').next().unwrap_or("<invalid>")
    ));
    let (config, pending) = with_flow(|state| {
        if LISTENER_GENERATION.load(Ordering::SeqCst) != generation {
            return Err(
                "This sign-in page is no longer active. Use the current sign-in page.".to_string(),
            );
        }
        match (&state.config, &state.pending) {
            (Some(config), Some(pending)) => Ok((config.clone(), pending.clone())),
            _ => Err("No authorization is in progress. Connect again.".to_string()),
        }
    })?;

    let validated =
        oauth::validate_callback_url(&config, &pending, callback_url, oauth::now_seconds());
    let processing = OAuthFlowStatus::Pending {
        provider_id: pending.provider_id.clone(),
        authorization_url: pending.authorization_url.clone(),
        expires_at: pending.expires_at,
    };
    // Either way the pending request is consumed: a used or failed state must
    // never validate twice.
    let consumed = with_flow(|state| {
        if LISTENER_GENERATION.load(Ordering::SeqCst) != generation {
            return false;
        }
        state.pending = None;
        state.result = Some(processing.clone());
        true
    });
    if !consumed {
        return Err(
            "This sign-in page is no longer active. Use the current sign-in page.".to_string(),
        );
    }
    let validated = validated.map_err(|error| {
        let error = error.message();
        with_flow(|state| {
            state.result = Some(OAuthFlowStatus::Failed {
                provider_id: pending.provider_id.clone(),
                error: error.clone(),
            });
        });
        error
    })?;

    let provider_id = config.provider_id.clone();
    let spawned = std::thread::Builder::new()
        .name("oauth-token-exchange".to_string())
        .spawn(move || {
            debug_log(&format!("token_exchange({provider_id}) START"));
            let result = finish_callback(&config, &validated);
            if LISTENER_GENERATION.load(Ordering::SeqCst) == generation {
                with_flow(|state| {
                    state.result =
                        Some(
                            result
                                .clone()
                                .unwrap_or_else(|error| OAuthFlowStatus::Failed {
                                    provider_id: provider_id.clone(),
                                    error,
                                }),
                        );
                });
            }
            debug_log(&format!(
                "token_exchange({provider_id}) {}",
                if result.is_ok() {
                    "COMPLETED"
                } else {
                    "FAILED"
                }
            ));
        });
    if spawned.is_err() {
        let error = "Could not start the OAuth token exchange.".to_string();
        with_flow(|state| {
            state.result = Some(OAuthFlowStatus::Failed {
                provider_id: pending.provider_id,
                error: error.clone(),
            });
        });
        return Err(error);
    }
    Ok(processing)
}

fn finish_callback(
    config: &ProviderOAuthConfig,
    validated: &oauth::ValidatedCallback,
) -> Result<OAuthFlowStatus, String> {
    let tokens = oauth::exchange_code(config, validated, oauth::now_seconds())
        .map_err(|error| error.message())?;
    if tokens.is_expired(oauth::now_seconds(), config.expiry_skew_secs) {
        return Err(OAuthError::InvalidTokenResponse(
            "The provider returned a token that is already expired. Reconnect.".to_string(),
        )
        .message());
    }
    store_tokens(&config.provider_id, &tokens)?;

    plugins::record_oauth_connection(
        &config.provider_id,
        tokens.provider_account_id.clone(),
        tokens.expires_at,
    )?;

    Ok(status_from_tokens(&config.provider_id, &tokens))
}

fn status_from_tokens(provider_id: &str, tokens: &TokenSet) -> OAuthFlowStatus {
    let metadata = tokens.metadata();
    OAuthFlowStatus::Completed {
        provider_id: provider_id.to_string(),
        account_label: metadata.provider_account_id,
        expires_at: metadata.expires_at,
        scopes: metadata.scopes,
    }
}

/// Stores the access token under the standard plugin credential (so MCP
/// launch injection and direct tool execution pick it up unchanged) and the
/// refresh token beside it.
fn store_tokens(provider_id: &str, tokens: &TokenSet) -> Result<(), String> {
    MacOsKeychainCredentialStore
        .save(&plugins::credential_id(provider_id), &tokens.access_token)
        .map_err(|error| error.message())?;
    if let Some(refresh_token) = &tokens.refresh_token {
        MacOsKeychainCredentialStore
            .save(&plugins::refresh_credential_id(provider_id), refresh_token)
            .map_err(|error| error.message())?;
    }
    Ok(())
}

/// Polls for the outcome of a started flow without consuming secrets.
pub fn status(provider_id: &str) -> Option<OAuthFlowStatus> {
    with_flow(|state| match &state.result {
        Some(result) if result_provider_id(result) == provider_id => Some(result.clone()),
        _ => {
            let pending = state.pending.as_ref()?;
            if pending.provider_id != provider_id {
                return None;
            }
            Some(OAuthFlowStatus::Pending {
                provider_id: pending.provider_id.clone(),
                authorization_url: pending.authorization_url.clone(),
                expires_at: pending.expires_at,
            })
        }
    })
}

fn result_provider_id(result: &OAuthFlowStatus) -> &str {
    match result {
        OAuthFlowStatus::Pending { provider_id, .. }
        | OAuthFlowStatus::Completed { provider_id, .. }
        | OAuthFlowStatus::Failed { provider_id, .. } => provider_id,
    }
}

/// Abandons a pending flow. The listener thread observes the generation bump
/// and exits; nothing was stored.
pub fn cancel(provider_id: &str) {
    let generation = LISTENER_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    debug_log(&format!(
        "cancel({provider_id}) generation_now={generation}"
    ));
    with_flow(|state| {
        let matches = state
            .pending
            .as_ref()
            .is_some_and(|pending| pending.provider_id == provider_id);
        if matches {
            state.pending = None;
            state.config = None;
        }
    });
}

/// Exchanges the stored refresh token for a fresh access token. On success
/// both keychain entries are updated and the record returns to Connected; on
/// an authorization failure the record becomes Expired so the UI offers a
/// reconnect instead of pretending the grant still works.
pub fn refresh(provider_id: &str) -> Result<OAuthFlowStatus, String> {
    let refresh_token = MacOsKeychainCredentialStore
        .read(&plugins::refresh_credential_id(provider_id))
        .map_err(|error| error.message())?
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{provider_id} has no refresh token. Reconnect it."))?;
    // Do not perform provider metadata discovery when there is nothing we can
    // refresh. This keeps launch-time recovery fast for grants whose provider
    // never issued a refresh token.
    let config = resolve_provider_config(provider_id)?;
    match oauth::refresh_token(&config, &refresh_token, oauth::now_seconds()) {
        Ok(tokens) => {
            store_tokens(provider_id, &tokens)?;
            plugins::record_oauth_connection(
                provider_id,
                tokens.provider_account_id.clone(),
                tokens.expires_at,
            )?;
            Ok(status_from_tokens(provider_id, &tokens))
        }
        Err(error) => {
            let expired = matches!(
                error,
                OAuthError::TokenEndpoint { .. } | OAuthError::InvalidTokenResponse(_)
            );
            if expired {
                let _ =
                    plugins::set_connection_status(provider_id, plugins::ConnectionStatus::Expired);
            }
            Err(error.message())
        }
    }
}

/* --- tests --- */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_provider_is_refused_before_any_network_work() {
        // No PROOFSTACK_OAUTH_* variables exist in the test environment, and
        // discovery only applies to catalogued plugins.
        let error = start("totally-unconfigured").unwrap_err();
        assert!(error.contains("not a known plugin"), "got: {error}");
    }

    #[test]
    fn completing_without_a_pending_flow_fails_closed() {
        cancel("github"); // ensure nothing pending
        let error = complete_with_callback_url(
            "http://127.0.0.1:43123/oauth/callback?code=x&state=y",
            LISTENER_GENERATION.load(Ordering::SeqCst),
        )
        .unwrap_err();
        assert!(error.contains("No authorization is in progress"));
    }

    #[test]
    fn cancelling_a_flow_clears_it() {
        cancel("some-provider");
        assert!(status("some-provider").is_none());
    }

    #[test]
    fn loopback_ports_are_only_taken_from_loopback_redirects() {
        assert_eq!(
            loopback_port("http://127.0.0.1:43123/oauth/callback"),
            Some(43123)
        );
        assert_eq!(loopback_port("http://localhost:9000/cb"), Some(9000));
        assert!(loopback_port("https://evil.example.com/cb").is_none());
    }

    #[test]
    fn callback_request_target_preserves_the_registered_origin() {
        assert_eq!(
            callback_url_from_target(
                "http://127.0.0.1:43123/oauth/callback",
                "/oauth/callback?code=test&state=pending",
            ),
            Ok("http://127.0.0.1:43123/oauth/callback?code=test&state=pending".to_string())
        );
        assert_eq!(
            callback_url_from_target(
                "http://localhost:9000/oauth/callback",
                "/oauth/callback?code=test&state=pending",
            ),
            Ok("http://localhost:9000/oauth/callback?code=test&state=pending".to_string())
        );
    }

    #[test]
    fn refresh_without_a_stored_token_reports_reconnect() {
        // No keychain entry exists for this id in tests (and on unsupported
        // platforms the store reports unavailable), so refresh must fail
        // closed with a reconnect instruction rather than pretend success.
        let outcome = refresh("provider-without-refresh-token");
        assert!(outcome.is_err(), "refresh without a token must fail");
    }

    /// Regression: after `start`, the loopback listener must actually be
    /// accepting TCP connections on the redirect port. A browser redirect that
    /// lands on a port nothing listens to is the "127.0.0.1 refused to
    /// connect" failure seen in the wild.
    #[test]
    fn start_spawns_a_listener_that_accepts_the_browser_redirect() {
        // Grab a free port the same way the OS would assign one.
        let probe = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind probe");
        let port = probe.local_addr().expect("probe addr").port();
        drop(probe);

        let provider = "listenerrepro";
        let prefix = "PROOFSTACK_OAUTH_LISTENERREPRO".to_string();
        let redirect = format!("http://127.0.0.1:{port}/oauth/callback");
        std::env::set_var(format!("{prefix}_CLIENT_ID"), "test-client");
        std::env::set_var(format!("{prefix}_REDIRECT_URI"), &redirect);
        std::env::set_var(
            format!("{prefix}_AUTHORIZATION_ENDPOINT"),
            "https://auth.example.test/authorize",
        );
        std::env::set_var(
            format!("{prefix}_TOKEN_ENDPOINT"),
            "https://auth.example.test/token",
        );
        // Public client (PKCE), exactly like the MCP OAuth flows use.
        std::env::set_var(format!("{prefix}_TOKEN_AUTH_METHOD"), "none");

        let view = match start(provider) {
            Ok(view) => view,
            Err(error) => {
                let env_check = ProviderOAuthConfig::from_env(provider).err();
                panic!(
                    "start failed: {error}\nfrom_env error: {env_check:?}\nCLIENT_ID={:?}\nREDIRECT_URI={:?}",
                    std::env::var(format!("{prefix}_CLIENT_ID")),
                    std::env::var(format!("{prefix}_REDIRECT_URI")),
                );
            }
        };
        assert!(
            view.authorization_url.contains("127.0.0.1")
                && view.authorization_url.contains(&format!("%3A{port}")),
            "authorization url should target the loopback port: {}",
            view.authorization_url
        );

        // Give the listener thread a moment to bind, then poll for up to 2s.
        let mut connected = None;
        for _ in 0..40 {
            match std::net::TcpStream::connect(("127.0.0.1", port)) {
                Ok(stream) => {
                    connected = Some(stream);
                    break;
                }
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        }

        // Clean up before asserting so the listener exits and env is restored.
        cancel(provider);
        std::env::remove_var(format!("{prefix}_CLIENT_ID"));
        std::env::remove_var(format!("{prefix}_REDIRECT_URI"));
        std::env::remove_var(format!("{prefix}_AUTHORIZATION_ENDPOINT"));
        std::env::remove_var(format!("{prefix}_TOKEN_ENDPOINT"));
        std::env::remove_var(format!("{prefix}_TOKEN_AUTH_METHOD"));

        assert!(
            connected.is_some(),
            "nothing was listening on the callback port {port} after start()"
        );
    }
}
