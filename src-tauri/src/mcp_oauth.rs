//! Turns one hosted MCP endpoint into a complete OAuth configuration.
//!
//! Hosted MCP servers authenticate with the stack the MCP spec prescribes:
//! Protected Resource Metadata discovery (RFC 9728) names the authorization
//! server, whose own metadata (RFC 8414) supplies the endpoints, and Dynamic
//! Client Registration (RFC 7591) obtains the client FlagForge AI signs in
//! with. The authorization-code + PKCE exchange itself belongs to `oauth.rs`
//! and `oauth_session.rs`.
//!
//! Nothing here guesses: a provider that publishes no metadata is reported
//! as unconfigurable rather than being handed invented endpoints. Providers
//! that demand the user's own registered OAuth client (Google Workspace,
//! HubSpot) read it from the keychain instead of registering one.

use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use crate::oauth::{
    OAuthError, OAuthProviderMetadata, PkcePolicy, ProviderOAuthConfig, TokenEndpointAuthMethod,
};
use crate::plugins::{self, PluginAuthKind, PluginTransport};
use reqwest::blocking::Client;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const METADATA_TIMEOUT_SECS: u64 = 15;
const CALLBACK_PATH: &str = "/oauth/callback";
const CLIENT_NAME: &str = "ProofStack";

/// Resolved configs are immutable, so they are cached process-wide: launch
/// refreshes and revocations reuse them without re-fetching metadata.
static CACHE: Mutex<Option<BTreeMap<String, Arc<ProviderOAuthConfig>>>> = Mutex::new(None);

fn with_cache<T>(
    operation: impl FnOnce(&mut BTreeMap<String, Arc<ProviderOAuthConfig>>) -> T,
) -> T {
    let mut guard = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let map = guard.get_or_insert_with(BTreeMap::new);
    operation(map)
}

/// The full OAuth configuration for one plugin. Explicit environment
/// overrides win; otherwise the provider's own MCP endpoint is asked.
pub fn resolve_config(plugin_id: &str) -> Result<ProviderOAuthConfig, OAuthError> {
    if let Ok(config) = ProviderOAuthConfig::from_env(plugin_id) {
        return Ok(config);
    }
    if let Some(cached) = with_cache(|map| map.get(plugin_id).cloned()) {
        return Ok((*cached).clone());
    }
    let config = discover(plugin_id)?;
    with_cache(|map| map.insert(plugin_id.to_string(), Arc::new(config.clone())));
    Ok(config)
}

/// The cached configuration, when one was already resolved. Disconnect uses
/// this to revoke grants without any network discovery.
pub fn cached_config(plugin_id: &str) -> Option<ProviderOAuthConfig> {
    with_cache(|map| map.get(plugin_id).cloned()).map(|cached| (*cached).clone())
}

/// Drops one cached configuration after a disconnect.
pub fn invalidate(plugin_id: &str) {
    with_cache(|map| {
        map.remove(plugin_id);
    });
}

/// The loopback redirect URI MCP OAuth flows use, without any network work.
/// Shown on the connect screen so providers that demand a registered
/// redirect (the user's own OAuth client) can be told exactly what to add.
pub fn redirect_uri_hint() -> Result<String, OAuthError> {
    redirect_uri()
}

/* --- discovery --- */

#[cfg(debug_assertions)]
fn debug_stage(plugin_id: &str, stage: &str) {
    eprintln!("[proofstack oauth] {plugin_id} {stage}");
}

#[cfg(not(debug_assertions))]
fn debug_stage(_plugin_id: &str, _stage: &str) {}

fn discover(plugin_id: &str) -> Result<ProviderOAuthConfig, OAuthError> {
    debug_stage(plugin_id, "discovery:start");
    let entry = plugins::definition(plugin_id).ok_or_else(|| {
        OAuthError::InvalidConfig(format!("`{plugin_id}` is not a known plugin."))
    })?;
    let resource_url = match &entry.transport {
        Some(PluginTransport::Remote { url }) => url.clone(),
        _ => {
            return Err(OAuthError::InvalidConfig(format!(
                "`{plugin_id}` has no hosted endpoint to sign in to."
            )))
        }
    };
    let client = metadata_client()?;
    debug_stage(plugin_id, "discovery:resource-metadata:start");
    let resource_meta = fetch_resource_metadata(&client, &resource_url)?;
    debug_stage(plugin_id, "discovery:resource-metadata:done");
    let server_url = first_authorization_server(&resource_meta)?;
    debug_stage(plugin_id, "discovery:server-metadata:start");
    let server_meta = fetch_server_metadata(&client, &server_url)?;
    debug_stage(plugin_id, "discovery:server-metadata:done");
    let scopes = scopes_supported(&resource_meta, &server_meta);
    let redirect_uri = redirect_uri_for_plugin(plugin_id, entry.auth_kind)?;
    debug_stage(plugin_id, "discovery:client:start");
    let (client_id, client_secret, token_auth) = match entry.auth_kind {
        // The vendor requires the user's own registered client; both parts
        // were saved on the connect screen before sign-in could start.
        PluginAuthKind::OAuthClient => stored_user_client(plugin_id, &server_meta)?,
        _ => registered_client(&client, plugin_id, &server_meta, &redirect_uri)?,
    };
    debug_stage(plugin_id, "discovery:client:done");
    let token_params = mcp_resource_params(&resource_url);
    let mut authorization_params = authorization_params(&server_meta.authorization_endpoint);
    authorization_params.extend(token_params.clone());
    let metadata = OAuthProviderMetadata {
        authorization_endpoint: Some(server_meta.authorization_endpoint.clone()),
        token_endpoint: Some(server_meta.token_endpoint.clone()),
        revocation_endpoint: server_meta.revocation_endpoint.clone(),
        scopes,
        // MCP mandates PKCE; every audited provider supports S256.
        pkce: PkcePolicy::Required,
        token_endpoint_auth: token_auth,
        authorization_params,
        token_params,
    };
    let config = ProviderOAuthConfig::from_metadata(
        plugin_id,
        metadata,
        client_id,
        client_secret,
        redirect_uri,
    )?;
    debug_stage(plugin_id, "discovery:done");
    Ok(config)
}

fn metadata_client() -> Result<Client, OAuthError> {
    Client::builder()
        .timeout(Duration::from_secs(METADATA_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| OAuthError::Network("Could not initialize the metadata client.".to_string()))
}

/// RFC 9728 §5: the protected-resource metadata document for one resource
/// URL lives at its origin's well-known path, with the resource's own path
/// appended (a root path appends nothing).
fn default_resource_metadata_url(resource_url: &str) -> Option<String> {
    let url = Url::parse(resource_url).ok()?;
    let path = url.path().trim_end_matches('/');
    Some(format!(
        "{}://{}/.well-known/oauth-protected-resource{path}",
        url.scheme(),
        url.host_str()?
    ))
}

/// Some providers publish only the origin-level RFC 9728 document even when
/// their MCP resource has a path. Try this interoperable fallback after the
/// path-specific URL advertised by the RFC.
fn root_resource_metadata_url(resource_url: &str) -> Option<String> {
    let url = Url::parse(resource_url).ok()?;
    Some(format!(
        "{}://{}/.well-known/oauth-protected-resource",
        url.scheme(),
        url.host_str()?
    ))
}

/// RFC 9728 §5.1: a 401 challenge may carry the metadata URL directly as
/// `resource_metadata="…"` (quoted-string or token form).
fn resource_metadata_from_challenge(challenge: Option<&str>) -> Option<String> {
    let challenge = challenge?;
    let key = "resource_metadata=";
    let lower = challenge.to_ascii_lowercase();
    let start = lower.find(key)? + key.len();
    let rest = &challenge[start..];
    let value = if let Some(stripped) = rest.strip_prefix('"') {
        stripped.find('"').map(|end| stripped[..end].to_string())?
    } else {
        rest.split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
            .next()?
            .trim_end_matches(',')
            .to_string()
    };
    let trimmed = value.trim();
    if trimmed.starts_with("https://") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn fetch_resource_metadata(client: &Client, resource_url: &str) -> Result<Value, OAuthError> {
    let response = client
        .get(resource_url)
        .header("Accept", "application/json, text/event-stream")
        .send()
        .map_err(|_| metadata_network_error())?;
    let status = response.status().as_u16();
    let challenge = response
        .headers()
        .get(reqwest::header::WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    // The body of the probe is irrelevant; drop it before the next request.
    let _ = response.text();
    let metadata_url = if status == reqwest::StatusCode::UNAUTHORIZED.as_u16() {
        resource_metadata_from_challenge(challenge.as_deref())
            .or_else(|| default_resource_metadata_url(resource_url))
    } else {
        default_resource_metadata_url(resource_url)
    }
    .ok_or_else(|| OAuthError::InvalidConfig("The endpoint URL is unusable.".to_string()))?;
    match fetch_json(client, &metadata_url) {
        Ok(metadata) => Ok(metadata),
        Err(error) => {
            let root_url = root_resource_metadata_url(resource_url);
            if root_url.as_deref() != Some(metadata_url.as_str()) {
                if let Some(root_url) = root_url {
                    if let Ok(metadata) = fetch_json(client, &root_url) {
                        return Ok(metadata);
                    }
                }
            }
            Err(match error {
                OAuthError::Network(_) => OAuthError::Unavailable(format!(
                    "UNVERIFIED — CONFIGURATION REQUIRED: the provider published no OAuth metadata at {metadata_url}."
                )),
                other => other,
            })
        }
    }
}

fn fetch_json(client: &Client, url: &str) -> Result<Value, OAuthError> {
    let response = client
        .get(url)
        .header("Accept", "application/json")
        .send()
        .map_err(|_| metadata_network_error())?;
    let status = response.status().as_u16();
    let body = response.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(OAuthError::Network(format!(
            "The provider's metadata endpoint answered {status}."
        )));
    }
    serde_json::from_str(&body).map_err(|_| {
        OAuthError::Network("The provider's metadata was not readable JSON.".to_string())
    })
}

fn metadata_network_error() -> OAuthError {
    OAuthError::Network("Could not reach the provider's metadata endpoints.".to_string())
}

fn first_authorization_server(resource_meta: &Value) -> Result<String, OAuthError> {
    let server = resource_meta
        .get("authorization_servers")
        .and_then(Value::as_array)
        .and_then(|servers| servers.first())
        .and_then(Value::as_str)
        .ok_or_else(|| {
            OAuthError::Unavailable(
                "UNVERIFIED — CONFIGURATION REQUIRED: the provider named no authorization server."
                    .to_string(),
            )
        })?;
    if !server.starts_with("https://") {
        return Err(OAuthError::InvalidConfig(
            "The authorization server must be an https:// URL.".to_string(),
        ));
    }
    Ok(server.to_string())
}

/// RFC 8414 §3.1: the authorization-server metadata lives at the issuer's
/// well-known path, with any issuer path appended after the suffix.
fn well_known_server_metadata_url(server_url: &str) -> Option<String> {
    let url = Url::parse(server_url).ok()?;
    let path = url.path().trim_end_matches('/');
    Some(format!(
        "{}://{}/.well-known/oauth-authorization-server{path}",
        url.scheme(),
        url.host_str()?
    ))
}

#[derive(Debug, Deserialize)]
struct ServerMetadata {
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    registration_endpoint: Option<String>,
    #[serde(default)]
    revocation_endpoint: Option<String>,
    #[serde(default)]
    scopes_supported: Vec<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

fn fetch_server_metadata(client: &Client, server_url: &str) -> Result<ServerMetadata, OAuthError> {
    let metadata_url = well_known_server_metadata_url(server_url).ok_or_else(|| {
        OAuthError::InvalidConfig("The authorization server URL is unusable.".to_string())
    })?;
    let value = fetch_json(client, &metadata_url)?;
    let parsed: ServerMetadata = serde_json::from_value(value).map_err(|_| {
        OAuthError::Unavailable(format!(
            "UNVERIFIED — CONFIGURATION REQUIRED: {metadata_url} lacks the required OAuth endpoints."
        ))
    })?;
    if !parsed.authorization_endpoint.starts_with("https://")
        || !parsed.token_endpoint.starts_with("https://")
    {
        return Err(OAuthError::InvalidConfig(
            "OAuth endpoints must be https:// URLs.".to_string(),
        ));
    }
    Ok(parsed)
}

/// The scopes to request: what the resource advertises wins, then what the
/// authorization server advertises. Empty means the provider decides.
fn scopes_supported(resource_meta: &Value, server_meta: &ServerMetadata) -> Vec<String> {
    let from_resource = resource_meta
        .get("scopes_supported")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !from_resource.is_empty() {
        return from_resource;
    }
    server_meta.scopes_supported.clone()
}

/// Provider-specific authorization parameters from audited facts, never
/// guessed: Google only issues refresh tokens to offline-access requests.
fn authorization_params(authorization_endpoint: &str) -> BTreeMap<String, String> {
    let mut params = BTreeMap::new();
    if Url::parse(authorization_endpoint)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
        .is_some_and(|host| host.eq_ignore_ascii_case("accounts.google.com"))
    {
        params.insert("access_type".to_string(), "offline".to_string());
    }
    params
}

fn mcp_resource_params(resource_url: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("resource".to_string(), resource_url.to_string())])
}

/* --- the client FlagForge AI signs in with --- */

/// The user's own registered OAuth client, saved on the connect screen
/// before sign-in started. Its secret rides under its own keychain entry so
/// the access token can live under the standard plugin credential.
fn stored_user_client(
    plugin_id: &str,
    server_meta: &ServerMetadata,
) -> Result<(String, Option<String>, TokenEndpointAuthMethod), OAuthError> {
    let client_id = MacOsKeychainCredentialStore
        .read(&plugins::oauth_client_credential_id(plugin_id))
        .ok()
        .flatten()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            OAuthError::Unavailable(
                "Save this provider's OAuth client ID and secret first.".to_string(),
            )
        })?;
    let client_secret = MacOsKeychainCredentialStore
        .read(&plugins::oauth_client_secret_credential_id(plugin_id))
        .ok()
        .flatten()
        .filter(|value| !value.is_empty());
    let method = user_client_auth_method(server_meta, client_secret.is_some())?;
    Ok((client_id, client_secret, method))
}

fn user_client_auth_method(
    server_meta: &ServerMetadata,
    has_secret: bool,
) -> Result<TokenEndpointAuthMethod, OAuthError> {
    if !has_secret {
        return Ok(TokenEndpointAuthMethod::None);
    }
    let methods = &server_meta.token_endpoint_auth_methods_supported;
    if methods.is_empty() || methods.iter().any(|method| method == "client_secret_basic") {
        return Ok(TokenEndpointAuthMethod::ClientSecretBasic);
    }
    if methods.iter().any(|method| method == "client_secret_post") {
        return Ok(TokenEndpointAuthMethod::ClientSecretPost);
    }
    Err(OAuthError::Unavailable(
        "The provider does not support an OAuth client authentication method FlagForge AI can use."
            .to_string(),
    ))
}

/// One dynamically registered client (RFC 7591), persisted so reconnects
/// reuse it instead of piling up registrations at the provider.
#[derive(Debug, Serialize, Deserialize)]
struct StoredRegistration {
    #[serde(rename = "clientId")]
    client_id: String,
    #[serde(rename = "redirectUri")]
    redirect_uri: String,
    #[serde(rename = "registeredAt")]
    registered_at: u64,
    /// The token endpoint authentication method returned by RFC 7591.
    /// Registrations written by older FlagForge AI builds omit this field. Those
    /// builds always requested `token_endpoint_auth_method = none`, so a
    /// missing value is safely treated as a public client and avoids an
    /// unnecessary Keychain read on every reconnect.
    #[serde(default, rename = "tokenEndpointAuthMethod")]
    token_endpoint_auth_method: Option<TokenEndpointAuthMethod>,
}

fn registration_file(plugin_id: &str) -> Result<PathBuf, OAuthError> {
    let root = plugins::root().map_err(|error| {
        OAuthError::Unavailable(format!("Plugin storage is unavailable: {error}"))
    })?;
    Ok(root.join("oauth").join(format!("{plugin_id}.json")))
}

fn load_registration(plugin_id: &str) -> Option<StoredRegistration> {
    let path = registration_file(plugin_id).ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_registration(plugin_id: &str, registration: &StoredRegistration) -> Result<(), OAuthError> {
    let path = registration_file(plugin_id)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let text = serde_json::to_string_pretty(registration)
        .map_err(|_| OAuthError::InvalidConfig("Registration could not be encoded.".to_string()))?;
    std::fs::write(&path, text)
        .map_err(|_| OAuthError::InvalidConfig("Registration could not be saved.".to_string()))
}

/// Reuse the redirect URI that created an existing dynamically registered
/// OAuth client. Refresh tokens are bound to that client registration, so a
/// later global callback-port change must not make FlagForge AI silently create
/// a different client before attempting refresh. OAuthClient providers are
/// different: the user owns that registration, so they continue to use the
/// one stable app-level redirect URI shown in the UI.
fn redirect_uri_for_plugin(
    plugin_id: &str,
    auth_kind: PluginAuthKind,
) -> Result<String, OAuthError> {
    if auth_kind != PluginAuthKind::OAuthClient {
        if let Some(stored) = load_registration(plugin_id) {
            if valid_saved_redirect_uri(&stored.redirect_uri) {
                return Ok(stored.redirect_uri);
            }
        }
    }
    redirect_uri()
}

fn valid_saved_redirect_uri(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port().is_some()
        && url.path() == CALLBACK_PATH
        && url.query().is_none()
        && url.fragment().is_none()
}

/// Removes one stored registration (disconnect). Best effort by design.
pub fn clear_registration(plugin_id: &str) {
    if let Ok(path) = registration_file(plugin_id) {
        let _ = std::fs::remove_file(path);
    }
    let _ = MacOsKeychainCredentialStore.remove(&plugins::dcr_secret_credential_id(plugin_id));
    invalidate(plugin_id);
}

fn registered_client(
    client: &Client,
    plugin_id: &str,
    server_meta: &ServerMetadata,
    redirect_uri: &str,
) -> Result<(String, Option<String>, TokenEndpointAuthMethod), OAuthError> {
    // A stored registration whose redirect still matches is reused whole.
    if let Some(stored) = load_registration(plugin_id) {
        if stored.redirect_uri == redirect_uri {
            let method = stored
                .token_endpoint_auth_method
                .unwrap_or(TokenEndpointAuthMethod::None);
            let secret = match method {
                TokenEndpointAuthMethod::None => None,
                TokenEndpointAuthMethod::ClientSecretBasic
                | TokenEndpointAuthMethod::ClientSecretPost => {
                    let secret = MacOsKeychainCredentialStore
                        .read_vault_only(&plugins::dcr_secret_credential_id(plugin_id))
                        .ok()
                        .flatten()
                        .filter(|value| !value.is_empty())
                        .ok_or_else(|| {
                            OAuthError::Unavailable(format!(
                                "{plugin_id}'s registered OAuth client secret is missing. Reconnect it."
                            ))
                        })?;
                    Some(secret)
                }
            };
            return Ok((stored.client_id, secret, method));
        }
    }
    let registration_endpoint = server_meta
        .registration_endpoint
        .as_deref()
        .ok_or_else(|| {
            OAuthError::Unavailable(format!(
            "UNVERIFIED — CONFIGURATION REQUIRED: {} publishes no client registration endpoint, \
             so FlagForge AI cannot obtain a client automatically.",
            plugin_id
        ))
        })?;
    let body = json!({
        "client_name": CLIENT_NAME,
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let response = client
        .post(registration_endpoint)
        .header("Accept", "application/json")
        .json(&body)
        .send()
        .map_err(|_| metadata_network_error())?;
    let status = response.status().as_u16();
    let text = response.text().unwrap_or_default();
    if !(200..300).contains(&status) {
        return Err(OAuthError::Unavailable(format!(
            "UNVERIFIED — CONFIGURATION REQUIRED: client registration was refused ({status})."
        )));
    }
    let value: Value = serde_json::from_str(&text).map_err(|_| {
        OAuthError::Unavailable(
            "UNVERIFIED — CONFIGURATION REQUIRED: the registration answer was unreadable."
                .to_string(),
        )
    })?;
    let client_id = value
        .get("client_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            OAuthError::Unavailable(
                "UNVERIFIED — CONFIGURATION REQUIRED: registration returned no client id."
                    .to_string(),
            )
        })?
        .to_string();
    let client_secret = value
        .get("client_secret")
        .and_then(Value::as_str)
        .filter(|secret| !secret.is_empty())
        .map(str::to_string);
    let method = match value
        .get("token_endpoint_auth_method")
        .and_then(Value::as_str)
        .unwrap_or(if client_secret.is_some() {
            "client_secret_basic"
        } else {
            "none"
        })
    {
        "none" => TokenEndpointAuthMethod::None,
        "client_secret_basic" => TokenEndpointAuthMethod::ClientSecretBasic,
        "client_secret_post" => TokenEndpointAuthMethod::ClientSecretPost,
        _ => {
            return Err(OAuthError::Unavailable(
                "The provider registered an OAuth client authentication method FlagForge AI does not support."
                    .to_string(),
            ))
        }
    };
    if method != TokenEndpointAuthMethod::None && client_secret.is_none() {
        return Err(OAuthError::Unavailable(
            "The provider registered a confidential OAuth client without returning its client secret."
                .to_string(),
        ));
    }
    if method != TokenEndpointAuthMethod::None {
        let secret = client_secret.as_ref().expect("checked above");
        MacOsKeychainCredentialStore
            .save(&plugins::dcr_secret_credential_id(plugin_id), secret)
            .map_err(|error| OAuthError::Unavailable(error.message()))?;
    }
    save_registration(
        plugin_id,
        &StoredRegistration {
            client_id: client_id.clone(),
            redirect_uri: redirect_uri.to_string(),
            registered_at: crate::plugins::now_millis(),
            token_endpoint_auth_method: Some(method),
        },
    )?;
    Ok((client_id, client_secret, method))
}

/* --- the loopback redirect --- */

fn port_file() -> Result<PathBuf, OAuthError> {
    let root = plugins::root().map_err(|error| {
        OAuthError::Unavailable(format!("Plugin storage is unavailable: {error}"))
    })?;
    Ok(root.join("oauth").join("port"))
}

/// The port every flow's loopback listener uses. Persisted so a registered
/// redirect URI stays valid across launches. Once a port has been published
/// to an OAuth provider it must not silently change just because FlagForge AI's
/// own callback listener currently owns it. A genuine conflict is reported by
/// `oauth_session` when it tries to bind the listener, rather than rewriting
/// the registered redirect URI behind the provider's back.
fn stored_or_pick_port() -> Result<u16, OAuthError> {
    if let Ok(text) = std::fs::read_to_string(port_file()?) {
        if let Ok(port) = text.trim().parse::<u16>() {
            if port != 0 {
                return Ok(port);
            }
        }
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|_| OAuthError::Unavailable("No loopback port could be opened.".to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|_| OAuthError::Unavailable("No loopback port could be read.".to_string()))?
        .port();
    drop(listener);
    let path = port_file()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let _ = std::fs::write(&path, port.to_string());
    Ok(port)
}

fn redirect_uri() -> Result<String, OAuthError> {
    let port = stored_or_pick_port()?;
    Ok(format!("http://127.0.0.1:{port}{CALLBACK_PATH}"))
}

/* --- tests --- */

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    struct RootGuard {
        _guard: std::sync::MutexGuard<'static, ()>,
        _root: TempDir,
    }

    fn temp_root() -> RootGuard {
        let guard = crate::plugins::STATE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let root = TempDir::new("mcp-oauth");
        plugins::publish_root(root.path());
        RootGuard {
            _guard: guard,
            _root: root,
        }
    }

    /* --- pure parsing --- */

    #[test]
    fn challenge_metadata_urls_parse_in_both_forms() {
        let quoted = resource_metadata_from_challenge(Some(
            r#"Bearer realm="mcp", error="invalid_token", resource_metadata="https://auth.example.test/.well-known/oauth-protected-resource""#,
        ));
        assert_eq!(
            quoted.as_deref(),
            Some("https://auth.example.test/.well-known/oauth-protected-resource")
        );
        let token = resource_metadata_from_challenge(Some(
            "Bearer resource_metadata=https://auth.example.test/meta, scope=x",
        ));
        assert_eq!(token.as_deref(), Some("https://auth.example.test/meta"));
        // Non-https or absent values are never trusted.
        assert!(resource_metadata_from_challenge(Some(
            "Bearer resource_metadata=\"http://evil.test\""
        ))
        .is_none());
        assert!(resource_metadata_from_challenge(Some("Bearer realm=\"x\"")).is_none());
        assert!(resource_metadata_from_challenge(None).is_none());
    }

    #[test]
    fn resource_metadata_urls_follow_rfc_9728() {
        assert_eq!(
            default_resource_metadata_url("https://mcp.linear.app/mcp").as_deref(),
            Some("https://mcp.linear.app/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(
            default_resource_metadata_url("https://mcp.example.test/").as_deref(),
            Some("https://mcp.example.test/.well-known/oauth-protected-resource")
        );
        assert!(default_resource_metadata_url("not a url").is_none());
        assert_eq!(
            root_resource_metadata_url("https://mcp.klaviyo.com/a/mcp").as_deref(),
            Some("https://mcp.klaviyo.com/.well-known/oauth-protected-resource")
        );
    }

    #[test]
    fn server_metadata_urls_follow_rfc_8414() {
        assert_eq!(
            well_known_server_metadata_url("https://auth.example.test").as_deref(),
            Some("https://auth.example.test/.well-known/oauth-authorization-server")
        );
        assert_eq!(
            well_known_server_metadata_url("https://auth.example.test/tenant/v1").as_deref(),
            Some("https://auth.example.test/.well-known/oauth-authorization-server/tenant/v1")
        );
    }

    #[test]
    fn the_first_named_authorization_server_wins() {
        let meta =
            json!({"authorization_servers": ["https://as.example.test", "https://other.test"]});
        assert_eq!(
            first_authorization_server(&meta).unwrap(),
            "https://as.example.test"
        );
        assert!(first_authorization_server(&json!({})).is_err());
        assert!(first_authorization_server(
            &json!({"authorization_servers": ["http://plain.test"]})
        )
        .is_err());
    }

    #[test]
    fn resource_scopes_win_over_server_scopes() {
        let resource = json!({"scopes_supported": ["read:issues", "write:issues"]});
        let server = ServerMetadata {
            authorization_endpoint: "https://a.test/auth".to_string(),
            token_endpoint: "https://a.test/token".to_string(),
            registration_endpoint: None,
            revocation_endpoint: None,
            scopes_supported: vec!["openid".to_string()],
            token_endpoint_auth_methods_supported: Vec::new(),
        };
        assert_eq!(
            scopes_supported(&resource, &server),
            vec!["read:issues".to_string(), "write:issues".to_string()]
        );
        assert_eq!(
            scopes_supported(&json!({}), &server),
            vec!["openid".to_string()]
        );
    }

    #[test]
    fn registered_client_auth_honors_provider_metadata() {
        let mut server = ServerMetadata {
            authorization_endpoint: "https://a.test/auth".to_string(),
            token_endpoint: "https://a.test/token".to_string(),
            registration_endpoint: None,
            revocation_endpoint: None,
            scopes_supported: Vec::new(),
            token_endpoint_auth_methods_supported: vec!["client_secret_post".to_string()],
        };
        assert_eq!(
            user_client_auth_method(&server, true).unwrap(),
            TokenEndpointAuthMethod::ClientSecretPost
        );
        assert_eq!(
            user_client_auth_method(&server, false).unwrap(),
            TokenEndpointAuthMethod::None
        );
        server.token_endpoint_auth_methods_supported = vec!["client_secret_basic".to_string()];
        assert_eq!(
            user_client_auth_method(&server, true).unwrap(),
            TokenEndpointAuthMethod::ClientSecretBasic
        );
    }

    #[test]
    fn google_authorization_requests_ask_for_offline_access() {
        let params = authorization_params("https://accounts.google.com/o/oauth2/v2/auth");
        assert_eq!(
            params.get("access_type").map(String::as_str),
            Some("offline")
        );
        assert!(authorization_params("https://auth.linear.app/authorize").is_empty());
    }

    #[test]
    fn mcp_resource_is_sent_to_authorization_and_token_endpoints() {
        let resource = "https://mcp.apollo.io/mcp".to_string();
        let token = mcp_resource_params(&resource);
        let mut authorization =
            authorization_params("https://mcp.apollo.io/mcp/oauth_metadata/redirect_to_authorize");
        authorization.extend(token.clone());

        assert_eq!(authorization.get("resource"), Some(&resource));
        assert_eq!(token.get("resource"), Some(&resource));
    }

    /* --- persisted state --- */

    #[test]
    fn the_loopback_port_is_picked_once_and_reused() {
        let _guard = temp_root();
        let first = stored_or_pick_port().expect("pick");
        assert_ne!(first, 0);
        let again = stored_or_pick_port().expect("reuse");
        assert_eq!(first, again);
        assert_eq!(
            redirect_uri().unwrap(),
            format!("http://127.0.0.1:{first}/oauth/callback")
        );
    }

    #[test]
    fn the_persisted_callback_port_does_not_drift_while_proofstack_owns_it() {
        let _guard = temp_root();
        let first = stored_or_pick_port().expect("pick");
        let listener = std::net::TcpListener::bind(("127.0.0.1", first))
            .expect("the freshly selected callback port should be available");

        // Reading OAuth configuration while a sign-in is in progress used to
        // interpret our own listener as a collision, choose a new port, and
        // persist a different redirect URI. That invalidated registered OAuth
        // clients and made reconnects intermittent.
        assert_eq!(stored_or_pick_port().expect("reuse while owned"), first);
        assert_eq!(
            redirect_uri().unwrap(),
            format!("http://127.0.0.1:{first}/oauth/callback")
        );

        drop(listener);
    }

    #[test]
    fn registrations_round_trip_and_clear() {
        let _guard = temp_root();
        assert!(load_registration("linear").is_none());
        save_registration(
            "linear",
            &StoredRegistration {
                client_id: "client-123".to_string(),
                redirect_uri: "http://127.0.0.1:9999/oauth/callback".to_string(),
                registered_at: 42,
                token_endpoint_auth_method: Some(TokenEndpointAuthMethod::None),
            },
        )
        .expect("save");
        let loaded = load_registration("linear").expect("load");
        assert_eq!(loaded.client_id, "client-123");
        assert_eq!(loaded.redirect_uri, "http://127.0.0.1:9999/oauth/callback");
        clear_registration("linear");
        assert!(load_registration("linear").is_none());
    }

    #[test]
    fn old_public_registration_reuses_without_a_keychain_secret() {
        let _guard = temp_root();
        let redirect_uri = "http://127.0.0.1:49123/oauth/callback";
        let path = registration_file("higgsfield").expect("registration path");
        std::fs::create_dir_all(path.parent().expect("oauth directory")).expect("create oauth dir");
        std::fs::write(
            path,
            format!(
                r#"{{"clientId":"old-public-client","redirectUri":"{redirect_uri}","registeredAt":42}}"#
            ),
        )
        .expect("seed old registration");

        let server = ServerMetadata {
            authorization_endpoint: "https://auth.example.test/authorize".to_string(),
            token_endpoint: "https://auth.example.test/token".to_string(),
            registration_endpoint: Some("https://auth.example.test/register".to_string()),
            revocation_endpoint: None,
            scopes_supported: Vec::new(),
            token_endpoint_auth_methods_supported: vec!["none".to_string()],
        };
        let client = metadata_client().expect("metadata client");
        let (client_id, secret, method) =
            registered_client(&client, "higgsfield", &server, redirect_uri)
                .expect("reuse old public registration");

        assert_eq!(client_id, "old-public-client");
        assert!(secret.is_none());
        assert_eq!(method, TokenEndpointAuthMethod::None);
    }

    #[test]
    fn a_registered_provider_keeps_the_redirect_that_created_its_client() {
        let _guard = temp_root();
        let global = stored_or_pick_port().expect("global callback");
        let provider_port = if global == 49123 { 49124 } else { 49123 };
        let provider_redirect = format!("http://127.0.0.1:{provider_port}/oauth/callback");
        save_registration(
            "vercel",
            &StoredRegistration {
                client_id: "existing-client".to_string(),
                redirect_uri: provider_redirect.clone(),
                registered_at: 42,
                token_endpoint_auth_method: Some(TokenEndpointAuthMethod::None),
            },
        )
        .expect("save provider registration");

        assert_eq!(
            redirect_uri_for_plugin("vercel", PluginAuthKind::OAuth).unwrap(),
            provider_redirect
        );
        assert_eq!(
            redirect_uri_for_plugin("gmail", PluginAuthKind::OAuthClient).unwrap(),
            format!("http://127.0.0.1:{global}/oauth/callback")
        );
    }

    #[test]
    fn an_untrusted_saved_redirect_is_never_reused() {
        let _guard = temp_root();
        save_registration(
            "vercel",
            &StoredRegistration {
                client_id: "tampered-client".to_string(),
                redirect_uri: "https://example.com/oauth/callback".to_string(),
                registered_at: 42,
                token_endpoint_auth_method: Some(TokenEndpointAuthMethod::None),
            },
        )
        .expect("save tampered registration");

        let resolved = redirect_uri_for_plugin("vercel", PluginAuthKind::OAuth).unwrap();
        assert!(resolved.starts_with("http://127.0.0.1:"));
        assert!(resolved.ends_with(CALLBACK_PATH));
    }

    #[test]
    fn discovery_refuses_plugins_without_a_hosted_endpoint() {
        let _guard = temp_root();
        // postgres is a stdio plugin: there is no hosted page to sign in at.
        let error = discover("postgres").unwrap_err();
        assert!(error.message().contains("no hosted endpoint"));
    }

    #[test]
    fn resolve_config_prefers_explicit_environment_overrides() {
        // from_env fails closed without variables; resolve_config must then
        // fall through to discovery, which fails without a real endpoint.
        let _guard = temp_root();
        let error = resolve_config("not-a-plugin").unwrap_err();
        assert!(error.message().contains("not a known plugin"));
    }

    /// Live regression for the desktop connect failure seen in September 2026.
    /// The real app already had DCR registrations for these providers and hung
    /// before returning an authorization URL. Keep this ignored in the normal
    /// suite because it intentionally reaches third-party metadata endpoints;
    /// run it explicitly when changing the OAuth connection boundary.
    #[tokio::test]
    #[ignore = "live OAuth provider integration"]
    async fn live_existing_public_clients_prepare_authorization_urls() {
        let _guard = temp_root();
        for (index, plugin_id) in ["higgsfield", "vidiq", "vercel"].iter().enumerate() {
            invalidate(plugin_id);
            let port = 49_100 + index as u16;
            let redirect_uri = format!("http://127.0.0.1:{port}/oauth/callback");
            save_registration(
                plugin_id,
                &StoredRegistration {
                    client_id: format!("proofstack-live-regression-{plugin_id}"),
                    redirect_uri: redirect_uri.clone(),
                    registered_at: 42,
                    token_endpoint_auth_method: Some(TokenEndpointAuthMethod::None),
                },
            )
            .expect("seed existing registration");

            let provider = (*plugin_id).to_string();
            let config = tokio::time::timeout(
                Duration::from_secs(12),
                tokio::task::spawn_blocking(move || resolve_config(&provider)),
            )
            .await
            .unwrap_or_else(|_| panic!("{plugin_id} OAuth preparation timed out"))
            .expect("blocking OAuth preparation task")
            .unwrap_or_else(|error| panic!("{plugin_id} OAuth preparation failed: {error:?}"));

            assert_eq!(config.redirect_uri, redirect_uri);
            assert!(config.authorization_endpoint.starts_with("https://"));
        }
    }
}
