//! Provider-agnostic OAuth 2.0 authorization-code support.
//!
//! This module deliberately owns protocol mechanics, not provider policy. A
//! caller supplies endpoints, client credentials and scopes that were obtained
//! from the provider's current documentation. Missing metadata is reported as
//! `UNVERIFIED — CONFIGURATION REQUIRED`; no endpoint or scope is guessed.
//!
//! Secrets (client secrets, authorization codes and tokens) stay in native
//! memory and are never serialized by this module. The public status types are
//! metadata-only so they can safely cross an IPC boundary.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rand::RngCore;
use reqwest::blocking::Client;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

/// Default lifetime for an authorization attempt. A pending attempt is kept
/// by the caller, normally in native application state, only for this window.
pub const DEFAULT_AUTHORIZATION_TTL_SECS: u64 = 600;
/// Refresh a token before its advertised expiry so an in-flight request does
/// not race the provider's clock.
pub const DEFAULT_EXPIRY_SKEW_SECS: u64 = 60;
const RANDOM_BYTES: usize = 32;
const MAX_FIELD_LENGTH: usize = 16 * 1024;
const MAX_ERROR_LENGTH: usize = 512;

/// How a provider wants the authorization-code exchange authenticated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TokenEndpointAuthMethod {
    /// RFC 6749 client authentication in the HTTP Basic header.
    #[default]
    ClientSecretBasic,
    /// RFC 6749 client authentication in the form body.
    ClientSecretPost,
    /// Public client; no client secret is sent.
    None,
}

/// PKCE policy documented by a provider.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PkcePolicy {
    /// The provider requires S256 PKCE.
    #[default]
    Required,
    /// The provider accepts PKCE; FlagForge AI uses it by default.
    Supported,
    /// The provider documents that PKCE is not applicable.
    Disabled,
}

impl PkcePolicy {
    fn enabled(self) -> bool {
        !matches!(self, Self::Disabled)
    }
}

/// Provider metadata that can be supplied by the catalog or loaded from
/// explicit environment variables. Endpoint fields remain optional so an
/// unconfigured provider cannot accidentally look connected.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthProviderMetadata {
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub pkce: PkcePolicy,
    #[serde(default)]
    pub token_endpoint_auth: TokenEndpointAuthMethod,
    /// Provider-specific authorization parameters, such as an audience. The
    /// caller is responsible for sourcing these from official documentation.
    #[serde(default)]
    pub authorization_params: BTreeMap<String, String>,
    /// Provider-specific token parameters documented by the provider.
    #[serde(default)]
    pub token_params: BTreeMap<String, String>,
}

/// Fully resolved OAuth configuration used only by native code.
///
/// `client_secret` intentionally has no `Serialize` implementation. Do not
/// move this value into workspace records or renderer-facing command payloads.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderOAuthConfig {
    pub provider_id: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub revocation_endpoint: Option<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub pkce: PkcePolicy,
    pub token_endpoint_auth: TokenEndpointAuthMethod,
    pub authorization_params: BTreeMap<String, String>,
    pub token_params: BTreeMap<String, String>,
    pub authorization_ttl_secs: u64,
    pub expiry_skew_secs: u64,
}

impl fmt::Debug for ProviderOAuthConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ProviderOAuthConfig")
            .field("provider_id", &self.provider_id)
            .field("authorization_endpoint", &self.authorization_endpoint)
            .field("token_endpoint", &self.token_endpoint)
            .field("revocation_endpoint", &self.revocation_endpoint)
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[redacted]"),
            )
            .field("redirect_uri", &self.redirect_uri)
            .field("scopes", &self.scopes)
            .field("pkce", &self.pkce)
            .field("token_endpoint_auth", &self.token_endpoint_auth)
            .field("authorization_params", &self.authorization_params)
            .field("token_params", &self.token_params)
            .field("authorization_ttl_secs", &self.authorization_ttl_secs)
            .field("expiry_skew_secs", &self.expiry_skew_secs)
            .finish()
    }
}

impl ProviderOAuthConfig {
    /// Resolve a complete config from catalog metadata and server-side client
    /// credentials. This is the preferred constructor for built-in providers.
    pub fn from_metadata(
        provider_id: &str,
        metadata: OAuthProviderMetadata,
        client_id: impl Into<String>,
        client_secret: Option<String>,
        redirect_uri: impl Into<String>,
    ) -> Result<Self, OAuthError> {
        let provider_id = validate_provider_id(provider_id)?;
        let client_id = validate_client_id(&client_id.into())?;
        let redirect_uri = validate_redirect_uri(&redirect_uri.into())?;
        let authorization_endpoint = required_endpoint(
            provider_id.as_str(),
            "authorization endpoint",
            metadata.authorization_endpoint,
        )?;
        let token_endpoint = required_endpoint(
            provider_id.as_str(),
            "token endpoint",
            metadata.token_endpoint,
        )?;
        let revocation_endpoint = metadata
            .revocation_endpoint
            .map(|value| validate_endpoint(&value, "revocation endpoint"))
            .transpose()?;
        let scopes = normalize_scopes(metadata.scopes)?;
        validate_client_auth(metadata.token_endpoint_auth, client_secret.as_deref())?;
        let authorization_params = validate_params(metadata.authorization_params)?;
        let token_params = validate_params(metadata.token_params)?;

        Ok(Self {
            provider_id,
            authorization_endpoint,
            token_endpoint,
            revocation_endpoint,
            client_id,
            client_secret,
            redirect_uri,
            scopes,
            pkce: metadata.pkce,
            token_endpoint_auth: metadata.token_endpoint_auth,
            authorization_params,
            token_params,
            authorization_ttl_secs: DEFAULT_AUTHORIZATION_TTL_SECS,
            expiry_skew_secs: DEFAULT_EXPIRY_SKEW_SECS,
        })
    }

    /// Resolve a config from explicit variables named
    /// `PROOFSTACK_OAUTH_<PROVIDER>_<FIELD>`. No provider defaults are used.
    pub fn from_env(provider_id: &str) -> Result<Self, OAuthError> {
        let provider_id = validate_provider_id(provider_id)?;
        let prefix = format!("PROOFSTACK_OAUTH_{}", env_provider_id(&provider_id));
        let metadata = OAuthProviderMetadata {
            authorization_endpoint: env_value(&format!("{prefix}_AUTHORIZATION_ENDPOINT")),
            token_endpoint: env_value(&format!("{prefix}_TOKEN_ENDPOINT")),
            revocation_endpoint: env_value(&format!("{prefix}_REVOCATION_ENDPOINT")),
            scopes: env_value(&format!("{prefix}_SCOPES"))
                .map(|value| split_scopes(&value))
                .unwrap_or_default(),
            pkce: env_value(&format!("{prefix}_PKCE"))
                .as_deref()
                .map(parse_pkce_policy)
                .transpose()?
                .unwrap_or_default(),
            token_endpoint_auth: env_value(&format!("{prefix}_TOKEN_AUTH_METHOD"))
                .as_deref()
                .map(parse_token_auth_method)
                .transpose()?
                .unwrap_or_default(),
            authorization_params: parse_param_env(&format!("{prefix}_AUTHORIZATION_PARAMS"))?,
            token_params: parse_param_env(&format!("{prefix}_TOKEN_PARAMS"))?,
        };
        let client_id = env_value(&format!("{prefix}_CLIENT_ID"));
        let client_secret = env_value(&format!("{prefix}_CLIENT_SECRET"));
        let redirect_uri = env_value(&format!("{prefix}_REDIRECT_URI"));
        let missing = [
            ("CLIENT_ID", client_id.is_none()),
            ("REDIRECT_URI", redirect_uri.is_none()),
            (
                "AUTHORIZATION_ENDPOINT",
                metadata.authorization_endpoint.is_none(),
            ),
            ("TOKEN_ENDPOINT", metadata.token_endpoint.is_none()),
        ]
        .into_iter()
        .filter_map(|(name, absent)| absent.then_some(name))
        .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(OAuthError::configuration_required(&provider_id, missing));
        }

        let mut config = Self::from_metadata(
            &provider_id,
            metadata,
            client_id.expect("checked above"),
            client_secret,
            redirect_uri.expect("checked above"),
        )?;
        // Optional lifetimes: an integration may shorten the pending window
        // or adjust the expiry skew, but never to zero.
        if let Some(raw) = env_value(&format!("{prefix}_AUTHORIZATION_TTL_SECS")) {
            let ttl = raw.parse::<u64>().map_err(|_| {
                OAuthError::InvalidConfig("Invalid authorization lifetime.".to_string())
            })?;
            config = config.with_authorization_ttl(ttl)?;
        }
        if let Some(raw) = env_value(&format!("{prefix}_EXPIRY_SKEW_SECS")) {
            let skew = raw
                .parse::<u64>()
                .map_err(|_| OAuthError::InvalidConfig("Invalid expiry skew.".to_string()))?;
            config = config.with_expiry_skew(skew);
        }
        Ok(config)
    }

    /// Set a shorter authorization lifetime for an integration or test.
    /// Values of zero are rejected so a pending request cannot be immediately
    /// stale by accident.
    pub fn with_authorization_ttl(mut self, ttl_secs: u64) -> Result<Self, OAuthError> {
        if ttl_secs == 0 {
            return Err(OAuthError::InvalidConfig(
                "Authorization lifetime must be greater than zero.".to_string(),
            ));
        }
        self.authorization_ttl_secs = ttl_secs;
        Ok(self)
    }

    /// Set the refresh skew. A zero skew is allowed for providers whose token
    /// expiry semantics are exact.
    pub fn with_expiry_skew(mut self, skew_secs: u64) -> Self {
        self.expiry_skew_secs = skew_secs;
        self
    }
}

/// Safe status metadata for a provider config. This type contains no client
/// secret and is suitable for a renderer response.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OAuthConfigView {
    pub provider_id: String,
    pub configured: bool,
    pub authorization_endpoint: Option<String>,
    pub redirect_uri: Option<String>,
    pub scopes: Vec<String>,
    pub pkce: PkcePolicy,
    pub token_endpoint_auth: TokenEndpointAuthMethod,
    pub configuration_error: Option<String>,
}

impl OAuthConfigView {
    pub fn configured(config: &ProviderOAuthConfig) -> Self {
        Self {
            provider_id: config.provider_id.clone(),
            configured: true,
            authorization_endpoint: Some(config.authorization_endpoint.clone()),
            redirect_uri: Some(config.redirect_uri.clone()),
            scopes: config.scopes.clone(),
            pkce: config.pkce,
            token_endpoint_auth: config.token_endpoint_auth,
            configuration_error: None,
        }
    }

    pub fn unavailable(provider_id: &str, error: &OAuthError) -> Self {
        Self {
            provider_id: provider_id.to_string(),
            configured: false,
            authorization_endpoint: None,
            redirect_uri: None,
            scopes: Vec::new(),
            pkce: PkcePolicy::default(),
            token_endpoint_auth: TokenEndpointAuthMethod::default(),
            configuration_error: Some(error.message()),
        }
    }
}

/// S256 PKCE values. The verifier is deliberately omitted from serialization
/// and debug output; it is needed only by the native callback/token exchange.
#[derive(Clone, PartialEq, Eq)]
pub struct PkcePair {
    verifier: String,
    challenge: String,
}

impl fmt::Debug for PkcePair {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PkcePair")
            .field("verifier", &"[redacted]")
            .field("challenge", &self.challenge)
            .finish()
    }
}

impl PkcePair {
    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    pub fn challenge(&self) -> &str {
        &self.challenge
    }
}

/// Generate a cryptographically random state value. The value is URL-safe,
/// has 256 bits of entropy, and carries no user/provider data.
pub fn generate_state() -> String {
    random_urlsafe(RANDOM_BYTES)
}

/// Generate a random RFC 7636 verifier and its S256 challenge.
pub fn generate_pkce() -> PkcePair {
    let verifier = random_urlsafe(RANDOM_BYTES);
    let digest = Sha256::digest(verifier.as_bytes());
    let challenge = URL_SAFE_NO_PAD.encode(digest);
    PkcePair {
        verifier,
        challenge,
    }
}

/// Validate a verifier against an expected S256 challenge.
pub fn validate_pkce(verifier: &str, expected_challenge: &str) -> Result<(), OAuthError> {
    if verifier.is_empty() || expected_challenge.is_empty() {
        return Err(OAuthError::InvalidPkce);
    }
    let digest = Sha256::digest(verifier.as_bytes());
    let actual = URL_SAFE_NO_PAD.encode(digest);
    if constant_time_equal(actual.as_bytes(), expected_challenge.as_bytes()) {
        Ok(())
    } else {
        Err(OAuthError::InvalidPkce)
    }
}

/// Compare OAuth state values in constant time.
pub fn validate_state(expected: &str, actual: &str) -> Result<(), OAuthError> {
    if expected.is_empty()
        || actual.is_empty()
        || !constant_time_equal(expected.as_bytes(), actual.as_bytes())
    {
        return Err(OAuthError::InvalidState);
    }
    Ok(())
}

/// A pending authorization request. Keep this in native process state until a
/// callback arrives or the request expires. `pkce` never crosses serialization.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingAuthorization {
    pub provider_id: String,
    pub state: String,
    pub pkce: Option<PkcePair>,
    pub redirect_uri: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub authorization_url: String,
}

impl fmt::Debug for PendingAuthorization {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingAuthorization")
            .field("provider_id", &self.provider_id)
            .field("state", &"[redacted]")
            .field("pkce", &self.pkce.as_ref().map(|_| "[redacted]"))
            .field("redirect_uri", &self.redirect_uri)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            // The URL embeds the state (and PKCE challenge) as query
            // parameters, so it is masked the same way before logging.
            .field(
                "authorization_url",
                &redact_url_secrets(&self.authorization_url),
            )
            .finish()
    }
}

/// Masks the `state` and `code_challenge` query values in an authorization
/// URL so a debug/log rendering cannot leak either. Everything else in the
/// URL stays readable.
fn redact_url_secrets(url: &str) -> String {
    let mut output = url.to_string();
    for key in ["state=", "code_challenge="] {
        let mut search_from = 0usize;
        while search_from < output.len() {
            let Some(relative) = output[search_from..].find(key) else {
                break;
            };
            let start = search_from + relative;
            let value_start = start + key.len();
            let end = output[value_start..]
                .find(['&', '#'])
                .map(|offset| value_start + offset)
                .unwrap_or(output.len());
            output.replace_range(value_start..end, "[redacted]");
            search_from = value_start + "[redacted]".len();
        }
    }
    output
}

impl PendingAuthorization {
    pub fn is_expired(&self, now_secs: u64) -> bool {
        now_secs >= self.expires_at
    }

    pub fn view(&self) -> AuthorizationRequestView {
        AuthorizationRequestView {
            provider_id: self.provider_id.clone(),
            authorization_url: self.authorization_url.clone(),
            expires_at: self.expires_at,
        }
    }
}

/// Renderer-safe representation of a pending request.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthorizationRequestView {
    pub provider_id: String,
    pub authorization_url: String,
    pub expires_at: u64,
}

/// Start an OAuth authorization request and construct the provider URL.
pub fn begin_authorization(
    config: &ProviderOAuthConfig,
    now_secs: u64,
) -> Result<PendingAuthorization, OAuthError> {
    let state = generate_state();
    let pkce = config.pkce.enabled().then(generate_pkce);
    let expires_at = now_secs.saturating_add(config.authorization_ttl_secs);
    let authorization_url = build_authorization_url(config, &state, pkce.as_ref())?;
    Ok(PendingAuthorization {
        provider_id: config.provider_id.clone(),
        state,
        pkce,
        redirect_uri: config.redirect_uri.clone(),
        created_at: now_secs,
        expires_at,
        authorization_url,
    })
}

/// Build an authorization URL from already-generated state and PKCE values.
/// This is useful when a caller persists pending state in its own store.
pub fn build_authorization_url(
    config: &ProviderOAuthConfig,
    state: &str,
    pkce: Option<&PkcePair>,
) -> Result<String, OAuthError> {
    if state.is_empty() {
        return Err(OAuthError::InvalidState);
    }
    if config.pkce.enabled() && pkce.is_none() {
        return Err(OAuthError::InvalidPkce);
    }
    if !config.pkce.enabled() && pkce.is_some() {
        return Err(OAuthError::InvalidPkce);
    }
    let mut url = Url::parse(&config.authorization_endpoint)
        .map_err(|_| OAuthError::InvalidConfig("Invalid authorization endpoint.".to_string()))?;
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in &config.authorization_params {
            query.append_pair(key, value);
        }
        query.append_pair("response_type", "code");
        query.append_pair("client_id", &config.client_id);
        query.append_pair("redirect_uri", &config.redirect_uri);
        if !config.scopes.is_empty() {
            query.append_pair("scope", &config.scopes.join(" "));
        }
        query.append_pair("state", state);
        if let Some(pkce) = pkce {
            query.append_pair("code_challenge", pkce.challenge());
            query.append_pair("code_challenge_method", "S256");
        }
    }
    Ok(url.into())
}

/// Callback query parameters returned by an OAuth provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallbackParams {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
    pub error_description: Option<String>,
    pub error_uri: Option<String>,
}

impl CallbackParams {
    /// Parse a raw query string. Duplicate security-sensitive keys are
    /// rejected rather than choosing an attacker-controlled value.
    pub fn from_query(query: &str) -> Result<Self, OAuthError> {
        let encoded = query.strip_prefix('?').unwrap_or(query);
        let parsed = Url::parse(&format!("http://localhost/callback?{encoded}"))
            .map_err(|_| OAuthError::InvalidCallback("Malformed callback query.".to_string()))?;
        let mut result = Self::default();
        for (key, value) in parsed.query_pairs() {
            let slot = match key.as_ref() {
                "code" => &mut result.code,
                "state" => &mut result.state,
                "error" => &mut result.error,
                "error_description" => &mut result.error_description,
                "error_uri" => &mut result.error_uri,
                _ => continue,
            };
            if slot.is_some() {
                return Err(OAuthError::InvalidCallback(format!(
                    "Duplicate callback parameter `{key}`."
                )));
            }
            let value = value.into_owned();
            if value.len() > MAX_FIELD_LENGTH || value.chars().any(char::is_control) {
                return Err(OAuthError::InvalidCallback(
                    "Callback parameter is invalid.".to_string(),
                ));
            }
            *slot = Some(value);
        }
        Ok(result)
    }

    /// Parse the query portion of an absolute callback URL.
    pub fn from_url(callback_url: &str) -> Result<Self, OAuthError> {
        let url = Url::parse(callback_url)
            .map_err(|_| OAuthError::InvalidCallback("Malformed callback URL.".to_string()))?;
        if url.fragment().is_some() {
            return Err(OAuthError::InvalidCallback(
                "Callback URL must not contain a fragment.".to_string(),
            ));
        }
        Self::from_query(url.query().unwrap_or_default())
    }
}

/// A validated authorization code ready for exchange.
#[derive(Clone, PartialEq, Eq)]
pub struct ValidatedCallback {
    pub provider_id: String,
    pub code: String,
    pub redirect_uri: String,
    pkce_verifier: Option<String>,
}

impl fmt::Debug for ValidatedCallback {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ValidatedCallback")
            .field("provider_id", &self.provider_id)
            .field("code", &"[redacted]")
            .field("redirect_uri", &self.redirect_uri)
            .field(
                "pkce_verifier",
                &self.pkce_verifier.as_ref().map(|_| "[redacted]"),
            )
            .finish()
    }
}

impl ValidatedCallback {
    fn pkce_verifier(&self) -> Option<&str> {
        self.pkce_verifier.as_deref()
    }
}

/// Validate a callback against a pending request and provider config.
pub fn validate_callback(
    config: &ProviderOAuthConfig,
    pending: &PendingAuthorization,
    callback: &CallbackParams,
    now_secs: u64,
) -> Result<ValidatedCallback, OAuthError> {
    if config.provider_id != pending.provider_id {
        return Err(OAuthError::ProviderMismatch);
    }
    if pending.is_expired(now_secs) {
        return Err(OAuthError::AuthorizationExpired);
    }
    let returned_state = callback.state.as_deref().ok_or(OAuthError::InvalidState)?;
    validate_state(&pending.state, returned_state)?;
    if let Some(error) = callback.error.as_deref() {
        return Err(OAuthError::ProviderDenied {
            code: safe_error_code(error),
            description: callback.error_description.as_deref().map(safe_description),
        });
    }
    if callback.error_description.is_some() || callback.error_uri.is_some() {
        return Err(OAuthError::InvalidCallback(
            "Provider returned an error without an error code.".to_string(),
        ));
    }
    let code = callback.code.as_deref().ok_or_else(|| {
        OAuthError::InvalidCallback("Provider did not return a code.".to_string())
    })?;
    validate_secret_field(code, "authorization code")?;
    if let Some(pkce) = pending.pkce.as_ref() {
        // The verifier is generated and retained by FlagForge AI; the callback
        // cannot supply one. FlagForge AI still re-checks that its own pair is
        // consistent before releasing the verifier, so a corrupted pending
        // request can never reach the token endpoint.
        if config.pkce.enabled() {
            validate_pkce(pkce.verifier(), pkce.challenge())?;
        }
    }
    Ok(ValidatedCallback {
        provider_id: pending.provider_id.clone(),
        code: code.to_string(),
        redirect_uri: pending.redirect_uri.clone(),
        pkce_verifier: pending
            .pkce
            .as_ref()
            .map(|pkce| pkce.verifier().to_string()),
    })
}

/// Validate both the registered redirect URI and callback query in one step.
pub fn validate_callback_url(
    config: &ProviderOAuthConfig,
    pending: &PendingAuthorization,
    callback_url: &str,
    now_secs: u64,
) -> Result<ValidatedCallback, OAuthError> {
    validate_redirect_match(&pending.redirect_uri, callback_url)?;
    let callback = CallbackParams::from_url(callback_url)?;
    validate_callback(config, pending, &callback, now_secs)
}

/// OAuth token response after strict parsing and expiry normalization.
///
/// This type intentionally does not implement `Serialize` or expose a normal
/// `Debug` representation. Store its secret fields through the native
/// credential boundary only.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenSet {
    pub access_token: String,
    pub token_type: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<u64>,
    pub scopes: Vec<String>,
    pub provider_account_id: Option<String>,
}

impl fmt::Debug for TokenSet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TokenSet")
            .field("access_token", &"[redacted]")
            .field("token_type", &self.token_type)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[redacted]"),
            )
            .field("expires_at", &self.expires_at)
            .field("scopes", &self.scopes)
            .field("provider_account_id", &self.provider_account_id)
            .finish()
    }
}

/// Secret-free token metadata for persistence/UI.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenMetadata {
    pub token_type: String,
    pub expires_at: Option<u64>,
    pub scopes: Vec<String>,
    pub provider_account_id: Option<String>,
}

impl TokenSet {
    pub fn metadata(&self) -> TokenMetadata {
        TokenMetadata {
            token_type: self.token_type.clone(),
            expires_at: self.expires_at,
            scopes: self.scopes.clone(),
            provider_account_id: self.provider_account_id.clone(),
        }
    }

    pub fn is_expired(&self, now_secs: u64, skew_secs: u64) -> bool {
        self.expires_at
            .map(|expires_at| now_secs.saturating_add(skew_secs) >= expires_at)
            .unwrap_or(false)
    }
}

/// Parse a successful OAuth token response body. `now_secs` is used to turn
/// the standard relative `expires_in` into an absolute expiry.
pub fn parse_token_response(body: &str, now_secs: u64) -> Result<TokenSet, OAuthError> {
    let value: serde_json::Value = serde_json::from_str(body).map_err(|_| {
        OAuthError::InvalidTokenResponse("Token response was not JSON.".to_string())
    })?;
    let object = value.as_object().ok_or_else(|| {
        OAuthError::InvalidTokenResponse("Token response was not an object.".to_string())
    })?;
    let access_token = object
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            OAuthError::InvalidTokenResponse(
                "Token response did not include an access token.".to_string(),
            )
        })?;
    validate_secret_field(access_token, "access token")?;
    let token_type = object
        .get("token_type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Bearer")
        .trim();
    if token_type.is_empty() || token_type.len() > 128 || token_type.chars().any(char::is_control) {
        return Err(OAuthError::InvalidTokenResponse(
            "Token response contained an invalid token type.".to_string(),
        ));
    }
    let refresh_token = object
        .get("refresh_token")
        .and_then(serde_json::Value::as_str)
        .map(|value| validate_secret_field(value, "refresh token").map(|_| value.to_string()))
        .transpose()?;
    let expires_at = parse_expiry(object, now_secs)?;
    let scopes = parse_scope_value(object.get("scope"))?;
    let provider_account_id = object
        .get("account_id")
        .or_else(|| object.get("user_id"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    Ok(TokenSet {
        access_token: access_token.to_string(),
        token_type: token_type.to_string(),
        refresh_token,
        expires_at,
        scopes,
        provider_account_id,
    })
}

/// Parse a provider error response without echoing arbitrary response bodies.
pub fn parse_error_response(status: u16, body: &str) -> OAuthError {
    let value = serde_json::from_str::<serde_json::Value>(body).ok();
    let code = value
        .as_ref()
        .and_then(|value| value.get("error"))
        .and_then(serde_json::Value::as_str)
        .map(safe_error_code);
    let description = value
        .as_ref()
        .and_then(|value| {
            value
                .get("error_description")
                .or_else(|| value.get("message"))
        })
        .and_then(serde_json::Value::as_str)
        .map(safe_description);
    OAuthError::TokenEndpoint {
        status,
        code,
        description,
    }
}

/// Exchange a validated code at the configured token endpoint.
pub fn exchange_code(
    config: &ProviderOAuthConfig,
    callback: &ValidatedCallback,
    now_secs: u64,
) -> Result<TokenSet, OAuthError> {
    if callback.provider_id != config.provider_id {
        return Err(OAuthError::ProviderMismatch);
    }
    let mut form = config.token_params.clone();
    form.insert("grant_type".to_string(), "authorization_code".to_string());
    form.insert("code".to_string(), callback.code.clone());
    form.insert("redirect_uri".to_string(), callback.redirect_uri.clone());
    form.insert("client_id".to_string(), config.client_id.clone());
    if let Some(verifier) = callback.pkce_verifier() {
        form.insert("code_verifier".to_string(), verifier.to_string());
    }
    send_token_request(config, form, now_secs)
}

/// Exchange a refresh token, retaining the old refresh token when a provider
/// rotates only the access token (RFC 6749 permits either behavior).
pub fn refresh_token(
    config: &ProviderOAuthConfig,
    refresh_token: &str,
    now_secs: u64,
) -> Result<TokenSet, OAuthError> {
    validate_secret_field(refresh_token, "refresh token")?;
    let mut form = config.token_params.clone();
    form.insert("grant_type".to_string(), "refresh_token".to_string());
    form.insert("refresh_token".to_string(), refresh_token.to_string());
    form.insert("client_id".to_string(), config.client_id.clone());
    let mut token = send_token_request(config, form, now_secs)?;
    if token.refresh_token.is_none() {
        token.refresh_token = Some(refresh_token.to_string());
    }
    Ok(token)
}

/// Revoke a token when the provider documents an RFC 7009 endpoint. A missing
/// revocation endpoint is an explicit unavailable condition, never a fake
/// success.
pub fn revoke_token(
    config: &ProviderOAuthConfig,
    token: &str,
    token_type_hint: Option<&str>,
) -> Result<(), OAuthError> {
    let endpoint = config.revocation_endpoint.as_deref().ok_or_else(|| {
        OAuthError::Unavailable(
            "UNVERIFIED — CONFIGURATION REQUIRED: revocation endpoint.".to_string(),
        )
    })?;
    validate_secret_field(token, "token")?;
    let mut form = BTreeMap::new();
    form.insert("token".to_string(), token.to_string());
    form.insert("client_id".to_string(), config.client_id.clone());
    if let Some(hint) = token_type_hint {
        if !hint.is_empty() && !hint.chars().any(char::is_control) {
            form.insert("token_type_hint".to_string(), hint.to_string());
        }
    }
    add_post_client_secret(config, &mut form);
    let client = http_client()?;
    let request = authenticated_request(client.post(endpoint), config).form(&form);
    let response = request.send().map_err(|_| {
        OAuthError::Network("Could not reach the provider's token revocation endpoint.".to_string())
    })?;
    let status = response.status().as_u16();
    if response.status().is_success() {
        Ok(())
    } else {
        let body = response.text().unwrap_or_default();
        Err(parse_error_response(status, &body).into_revocation())
    }
}

fn send_token_request(
    config: &ProviderOAuthConfig,
    mut form: BTreeMap<String, String>,
    now_secs: u64,
) -> Result<TokenSet, OAuthError> {
    add_post_client_secret(config, &mut form);
    let client = http_client()?;
    let request = authenticated_request(client.post(&config.token_endpoint), config).form(&form);
    let response = request.send().map_err(|_| {
        OAuthError::Network("Could not reach the provider's token endpoint.".to_string())
    })?;
    let status = response.status().as_u16();
    let body = response.text().map_err(|_| OAuthError::TokenEndpoint {
        status,
        code: None,
        description: Some("Provider returned an unreadable token response.".to_string()),
    })?;
    if !status_is_success(status) {
        return Err(parse_error_response(status, &body));
    }
    parse_token_response(&body, now_secs)
}

fn add_post_client_secret(config: &ProviderOAuthConfig, form: &mut BTreeMap<String, String>) {
    if config.token_endpoint_auth == TokenEndpointAuthMethod::ClientSecretPost {
        if let Some(secret) = &config.client_secret {
            form.insert("client_secret".to_string(), secret.clone());
        }
    }
}

fn authenticated_request(
    request: reqwest::blocking::RequestBuilder,
    config: &ProviderOAuthConfig,
) -> reqwest::blocking::RequestBuilder {
    match config.token_endpoint_auth {
        TokenEndpointAuthMethod::ClientSecretBasic => match config.client_secret.as_deref() {
            Some(secret) => request.basic_auth(&config.client_id, Some(secret)),
            None => request,
        },
        TokenEndpointAuthMethod::ClientSecretPost | TokenEndpointAuthMethod::None => request,
    }
}

fn http_client() -> Result<Client, OAuthError> {
    Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        // Never follow a redirect from a token endpoint: a misconfigured
        // endpoint must not forward a form containing a code or token.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| OAuthError::Network("Could not initialize the OAuth HTTP client.".to_string()))
}

fn status_is_success(status: u16) -> bool {
    (200..300).contains(&status)
}

fn parse_expiry(
    object: &serde_json::Map<String, serde_json::Value>,
    now_secs: u64,
) -> Result<Option<u64>, OAuthError> {
    if let Some(expires_in) = object.get("expires_in") {
        let seconds = parse_u64(expires_in).ok_or_else(|| {
            OAuthError::InvalidTokenResponse("Token expiry was invalid.".to_string())
        })?;
        return Ok(Some(now_secs.saturating_add(seconds)));
    }
    if let Some(expires_at) = object.get("expires_at") {
        let absolute = parse_u64(expires_at).ok_or_else(|| {
            OAuthError::InvalidTokenResponse("Token expiry was invalid.".to_string())
        })?;
        // Providers occasionally return milliseconds despite the OAuth
        // convention. Normalize only values that are unambiguously in ms.
        return Ok(Some(if absolute > 10_000_000_000 {
            absolute / 1_000
        } else {
            absolute
        }));
    }
    Ok(None)
}

fn parse_u64(value: &serde_json::Value) -> Option<u64> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.trim().parse::<u64>().ok())
}

fn parse_scope_value(value: Option<&serde_json::Value>) -> Result<Vec<String>, OAuthError> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let scopes = if let Some(text) = value.as_str() {
        split_scopes(text)
    } else if let Some(items) = value.as_array() {
        items
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_string)
            .collect()
    } else {
        return Err(OAuthError::InvalidTokenResponse(
            "Token scopes were invalid.".to_string(),
        ));
    };
    normalize_scopes(scopes)
}

fn normalize_scopes(scopes: Vec<String>) -> Result<Vec<String>, OAuthError> {
    let mut unique = BTreeSet::new();
    for scope in scopes.into_iter().flat_map(|scope| {
        scope
            .split_whitespace()
            .map(str::to_string)
            .collect::<Vec<_>>()
    }) {
        if scope.is_empty() || scope.len() > 512 || scope.chars().any(char::is_control) {
            return Err(OAuthError::InvalidConfig(
                "Provider scope is invalid.".to_string(),
            ));
        }
        unique.insert(scope);
    }
    Ok(unique.into_iter().collect())
}

fn validate_client_auth(
    method: TokenEndpointAuthMethod,
    secret: Option<&str>,
) -> Result<(), OAuthError> {
    match method {
        TokenEndpointAuthMethod::None => Ok(()),
        TokenEndpointAuthMethod::ClientSecretBasic | TokenEndpointAuthMethod::ClientSecretPost => {
            let secret = secret
                .ok_or_else(|| OAuthError::configuration_required("provider", ["CLIENT_SECRET"]))?;
            validate_secret_field(secret, "client secret")
        }
    }
}

fn required_endpoint(
    provider_id: &str,
    label: &str,
    endpoint: Option<String>,
) -> Result<String, OAuthError> {
    endpoint
        .ok_or_else(|| OAuthError::configuration_required(provider_id, [label]))
        .and_then(|value| validate_endpoint(&value, label))
}

fn validate_endpoint(raw: &str, label: &str) -> Result<String, OAuthError> {
    let value = raw.trim();
    let url =
        Url::parse(value).map_err(|_| OAuthError::InvalidConfig(format!("Invalid {label}.")))?;
    if url.fragment().is_some() || url.username() != "" || url.password().is_some() {
        return Err(OAuthError::InvalidConfig(format!("Invalid {label}.")));
    }
    let Some(host) = url.host_str() else {
        return Err(OAuthError::InvalidConfig(format!("Invalid {label}.")));
    };
    let https = url.scheme().eq_ignore_ascii_case("https");
    let loopback_http = url.scheme().eq_ignore_ascii_case("http") && is_loopback(host);
    if !https && !loopback_http {
        return Err(OAuthError::InvalidConfig(format!(
            "The {label} must use https://."
        )));
    }
    Ok(value.to_string())
}

fn validate_redirect_uri(raw: &str) -> Result<String, OAuthError> {
    let value = raw.trim();
    let url = Url::parse(value)
        .map_err(|_| OAuthError::InvalidConfig("Invalid redirect URI.".to_string()))?;
    if url.fragment().is_some() || url.username() != "" || url.password().is_some() {
        return Err(OAuthError::InvalidConfig(
            "Invalid redirect URI.".to_string(),
        ));
    }
    let Some(host) = url.host_str() else {
        return Err(OAuthError::InvalidConfig(
            "Invalid redirect URI.".to_string(),
        ));
    };
    let allowed = url.scheme().eq_ignore_ascii_case("https")
        || (url.scheme().eq_ignore_ascii_case("http") && is_loopback(host));
    if !allowed {
        return Err(OAuthError::InvalidConfig(
            "The redirect URI must use https:// or a loopback http:// address.".to_string(),
        ));
    }
    Ok(value.to_string())
}

fn validate_redirect_match(expected: &str, callback_url: &str) -> Result<(), OAuthError> {
    let expected = Url::parse(expected)
        .map_err(|_| OAuthError::InvalidConfig("Invalid redirect URI.".to_string()))?;
    let callback = Url::parse(callback_url)
        .map_err(|_| OAuthError::InvalidCallback("Malformed callback URL.".to_string()))?;
    let same = expected.scheme() == callback.scheme()
        && expected.host_str() == callback.host_str()
        && expected.port_or_known_default() == callback.port_or_known_default()
        && expected.path() == callback.path();
    if !same || callback.fragment().is_some() {
        return Err(OAuthError::InvalidCallback(
            "Callback redirect URI does not match the pending request.".to_string(),
        ));
    }
    Ok(())
}

fn validate_provider_id(raw: &str) -> Result<String, OAuthError> {
    let value = raw.trim().to_ascii_lowercase();
    if value.is_empty()
        || value.len() > 64
        || value
            .chars()
            .any(|character| !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_')))
    {
        return Err(OAuthError::InvalidConfig(
            "Invalid provider id.".to_string(),
        ));
    }
    Ok(value)
}

fn validate_client_id(value: &str) -> Result<String, OAuthError> {
    let value = value.trim();
    if value.is_empty() || value.len() > MAX_FIELD_LENGTH || value.chars().any(char::is_control) {
        return Err(OAuthError::InvalidConfig(
            "Invalid OAuth client id.".to_string(),
        ));
    }
    Ok(value.to_string())
}

fn validate_secret_field(value: &str, label: &str) -> Result<(), OAuthError> {
    if value.is_empty() || value.len() > MAX_FIELD_LENGTH || value.chars().any(char::is_control) {
        return Err(OAuthError::InvalidCallback(format!("Invalid {label}.")));
    }
    Ok(())
}

fn validate_params(
    params: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, OAuthError> {
    for (key, value) in &params {
        if key.is_empty()
            || key.len() > 256
            || value.len() > MAX_FIELD_LENGTH
            || key.chars().any(char::is_control)
            || value.chars().any(char::is_control)
        {
            return Err(OAuthError::InvalidConfig(
                "Provider OAuth parameter is invalid.".to_string(),
            ));
        }
    }
    Ok(params)
}

fn random_urlsafe(length: usize) -> String {
    let mut bytes = vec![0u8; length];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    let mut difference = (left.len() ^ right.len()) as u8;
    let width = left.len().max(right.len());
    for index in 0..width {
        difference |=
            left.get(index).copied().unwrap_or(0) ^ right.get(index).copied().unwrap_or(0);
    }
    difference == 0
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host.starts_with("127.")
}

fn env_provider_id(provider_id: &str) -> String {
    provider_id
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn split_scopes(value: &str) -> Vec<String> {
    value
        .split(|character: char| character.is_ascii_whitespace() || character == ',')
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_pkce_policy(value: &str) -> Result<PkcePolicy, OAuthError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "required" | "true" | "s256" => Ok(PkcePolicy::Required),
        "supported" | "optional" => Ok(PkcePolicy::Supported),
        "disabled" | "false" | "none" => Ok(PkcePolicy::Disabled),
        _ => Err(OAuthError::InvalidConfig(
            "Invalid PKCE policy.".to_string(),
        )),
    }
}

fn parse_token_auth_method(value: &str) -> Result<TokenEndpointAuthMethod, OAuthError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "basic" | "client_secret_basic" => Ok(TokenEndpointAuthMethod::ClientSecretBasic),
        "post" | "client_secret_post" => Ok(TokenEndpointAuthMethod::ClientSecretPost),
        "none" | "public" => Ok(TokenEndpointAuthMethod::None),
        _ => Err(OAuthError::InvalidConfig(
            "Invalid token endpoint authentication method.".to_string(),
        )),
    }
}

fn parse_param_env(name: &str) -> Result<BTreeMap<String, String>, OAuthError> {
    let Some(value) = env_value(name) else {
        return Ok(BTreeMap::new());
    };
    let parsed = serde_json::from_str::<BTreeMap<String, String>>(&value).map_err(|_| {
        OAuthError::InvalidConfig(format!(
            "{name} must be a JSON object of string parameters."
        ))
    })?;
    validate_params(parsed)
}

fn safe_error_code(value: &str) -> String {
    let value = value.trim();
    if value.is_empty()
        || value.len() > 128
        || value
            .chars()
            .any(|character| !(character.is_ascii_alphanumeric() || matches!(character, '_' | '-')))
    {
        "provider_error".to_string()
    } else {
        value.to_string()
    }
}

fn safe_description(value: &str) -> String {
    let mut output = String::with_capacity(value.len().min(MAX_ERROR_LENGTH));
    for character in value.trim().chars().take(MAX_ERROR_LENGTH) {
        if character.is_control() {
            output.push(' ');
        } else {
            output.push(character);
        }
    }
    // Descriptions are provider-controlled and may accidentally echo a code
    // or token. Remove the common key=value forms before exposing them. The
    // scan always advances past each redaction, so a key whose value is now
    // `[redacted]` can never match itself again.
    let mut redacted = output;
    for key in [
        "access_token=",
        "refresh_token=",
        "authorization_code=",
        "client_secret=",
        "code=",
        "token=",
    ] {
        let mut search_from = 0usize;
        while search_from < redacted.len() {
            let Some(relative) = redacted[search_from..].to_ascii_lowercase().find(key) else {
                break;
            };
            let start = search_from + relative;
            let value_start = start + key.len();
            let end = redacted[value_start..]
                .find(|character: char| {
                    character.is_ascii_whitespace() || character == '&' || character == ','
                })
                .map(|offset| value_start + offset)
                .unwrap_or(redacted.len());
            redacted.replace_range(value_start..end, "[redacted]");
            search_from = value_start + "[redacted]".len();
        }
    }
    redacted
}

/// Errors returned by config, callback and token operations. Every displayed
/// message is intentionally generic enough that provider responses cannot
/// leak credentials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthError {
    Unavailable(String),
    InvalidConfig(String),
    InvalidState,
    InvalidPkce,
    ProviderMismatch,
    AuthorizationExpired,
    InvalidCallback(String),
    ProviderDenied {
        code: String,
        description: Option<String>,
    },
    InvalidTokenResponse(String),
    TokenEndpoint {
        status: u16,
        code: Option<String>,
        description: Option<String>,
    },
    Revocation {
        status: u16,
        code: Option<String>,
        description: Option<String>,
    },
    Network(String),
}

impl OAuthError {
    fn configuration_required<I, S>(provider_id: &str, missing: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let fields = missing
            .into_iter()
            .map(|field| field.as_ref().to_string())
            .collect::<Vec<_>>();
        Self::Unavailable(format!(
            "UNVERIFIED — CONFIGURATION REQUIRED: {} OAuth configuration is missing {}.",
            provider_id,
            fields.join(", ")
        ))
    }

    pub fn message(&self) -> String {
        match self {
            Self::Unavailable(message)
            | Self::InvalidConfig(message)
            | Self::InvalidCallback(message)
            | Self::InvalidTokenResponse(message)
            | Self::Network(message) => message.clone(),
            Self::InvalidState => {
                "OAuth state validation failed. Start connecting again.".to_string()
            }
            Self::InvalidPkce => {
                "OAuth PKCE validation failed. Start connecting again.".to_string()
            }
            Self::ProviderMismatch => {
                "OAuth provider did not match the pending request.".to_string()
            }
            Self::AuthorizationExpired => {
                "The OAuth authorization request expired. Start again.".to_string()
            }
            Self::ProviderDenied { code, .. } => match code.as_str() {
                "access_denied" => "Authorization was denied by the provider.".to_string(),
                "temporarily_unavailable" => "The provider is temporarily unavailable.".to_string(),
                _ => format!("The provider declined authorization ({code})."),
            },
            Self::TokenEndpoint { status, code, .. } => {
                format_endpoint_error("token", *status, code.as_deref())
            }
            Self::Revocation { status, code, .. } => {
                format_endpoint_error("revocation", *status, code.as_deref())
            }
        }
    }

    fn into_revocation(self) -> Self {
        match self {
            Self::TokenEndpoint {
                status,
                code,
                description,
            } => Self::Revocation {
                status,
                code,
                description,
            },
            other => other,
        }
    }
}

fn format_endpoint_error(kind: &str, status: u16, code: Option<&str>) -> String {
    match code {
        Some(code) => format!("OAuth {kind} request failed ({status}, {code})."),
        None => format!("OAuth {kind} request failed ({status})."),
    }
}

impl fmt::Display for OAuthError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message())
    }
}

impl std::error::Error for OAuthError {}

fn current_epoch_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Use the system clock when callers do not need deterministic timestamps.
pub fn now_seconds() -> u64 {
    current_epoch_seconds()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ProviderOAuthConfig {
        ProviderOAuthConfig::from_metadata(
            "github",
            OAuthProviderMetadata {
                authorization_endpoint: Some("https://github.example/authorize".to_string()),
                token_endpoint: Some("https://github.example/token".to_string()),
                revocation_endpoint: Some("https://github.example/revoke".to_string()),
                scopes: vec!["read:user".to_string(), "repo".to_string()],
                pkce: PkcePolicy::Required,
                token_endpoint_auth: TokenEndpointAuthMethod::ClientSecretBasic,
                authorization_params: BTreeMap::new(),
                token_params: BTreeMap::new(),
            },
            "client-id",
            Some("client-secret".to_string()),
            "http://127.0.0.1:43123/oauth/callback",
        )
        .unwrap()
    }

    #[test]
    fn state_and_pkce_are_random_and_validate() {
        let state_a = generate_state();
        let state_b = generate_state();
        assert_ne!(state_a, state_b);
        assert!(validate_state(&state_a, &state_a).is_ok());
        assert!(matches!(
            validate_state(&state_a, &state_b),
            Err(OAuthError::InvalidState)
        ));

        let pair = generate_pkce();
        assert!(pair.verifier().len() >= 43);
        assert!(validate_pkce(pair.verifier(), pair.challenge()).is_ok());
        assert!(matches!(
            validate_pkce("tampered", pair.challenge()),
            Err(OAuthError::InvalidPkce)
        ));
        assert!(!format!("{pair:?}").contains(pair.verifier()));
    }

    #[test]
    fn client_secret_post_adds_secret_to_form_only_for_post_auth() {
        let mut config = config();
        let mut form = BTreeMap::new();
        add_post_client_secret(&config, &mut form);
        assert!(!form.contains_key("client_secret"));

        config.token_endpoint_auth = TokenEndpointAuthMethod::ClientSecretPost;
        add_post_client_secret(&config, &mut form);
        assert_eq!(
            form.get("client_secret").map(String::as_str),
            Some("client-secret")
        );
    }

    #[test]
    fn authorization_url_contains_required_encoded_parameters() {
        let request = begin_authorization(&config(), 100).unwrap();
        let url = Url::parse(&request.authorization_url).unwrap();
        let pairs = url.query_pairs().collect::<BTreeMap<_, _>>();
        assert_eq!(
            pairs.get("response_type").map(|value| value.as_ref()),
            Some("code")
        );
        assert_eq!(
            pairs.get("client_id").map(|value| value.as_ref()),
            Some("client-id")
        );
        assert_eq!(
            pairs.get("redirect_uri").map(|value| value.as_ref()),
            Some("http://127.0.0.1:43123/oauth/callback")
        );
        assert_eq!(
            pairs.get("scope").map(|value| value.as_ref()),
            Some("read:user repo")
        );
        assert_eq!(
            pairs
                .get("code_challenge_method")
                .map(|value| value.as_ref()),
            Some("S256")
        );
        assert_eq!(
            pairs.get("state").map(|value| value.as_ref()),
            Some(request.state.as_str())
        );
        assert_eq!(request.created_at, 100);
        assert_eq!(request.expires_at, 700);
        assert!(!format!("{request:?}").contains(request.state.as_str()));
    }

    #[test]
    fn callback_validation_rejects_tampering_expiry_and_denial() {
        let config = config();
        let pending = begin_authorization(&config, 100).unwrap();
        let callback = CallbackParams {
            code: Some("auth-code".to_string()),
            state: Some(pending.state.clone()),
            ..CallbackParams::default()
        };
        let validated = validate_callback(&config, &pending, &callback, 101).unwrap();
        assert_eq!(validated.provider_id, "github");
        assert!(!format!("{validated:?}").contains("auth-code"));

        let mut bad = callback.clone();
        bad.state = Some("wrong".to_string());
        assert!(matches!(
            validate_callback(&config, &pending, &bad, 101),
            Err(OAuthError::InvalidState)
        ));

        let denied = CallbackParams {
            state: Some(pending.state.clone()),
            error: Some("access_denied".to_string()),
            error_description: Some("user canceled".to_string()),
            ..CallbackParams::default()
        };
        assert!(matches!(
            validate_callback(&config, &pending, &denied, 101),
            Err(OAuthError::ProviderDenied { .. })
        ));
        assert!(matches!(
            validate_callback(&config, &pending, &callback, 700),
            Err(OAuthError::AuthorizationExpired)
        ));
    }

    #[test]
    fn callback_query_parser_decodes_values_and_rejects_duplicates() {
        let parsed = CallbackParams::from_query("code=a%20b&state=s%2B1").unwrap();
        assert_eq!(parsed.code.as_deref(), Some("a b"));
        assert_eq!(parsed.state.as_deref(), Some("s+1"));
        assert!(matches!(
            CallbackParams::from_query("code=a&code=b&state=s"),
            Err(OAuthError::InvalidCallback(_))
        ));
    }

    #[test]
    fn callback_url_requires_registered_loopback_path() {
        let config = config();
        let pending = begin_authorization(&config, 100).unwrap();
        let callback = format!(
            "http://127.0.0.1:43123/wrong?code=x&state={}",
            pending.state
        );
        assert!(matches!(
            validate_callback_url(&config, &pending, &callback, 101),
            Err(OAuthError::InvalidCallback(_))
        ));
    }

    #[test]
    fn token_response_normalizes_expiry_scopes_and_hides_secrets() {
        let body = r#"{
            "access_token":"access-secret",
            "refresh_token":"refresh-secret",
            "token_type":"Bearer",
            "expires_in":"3600",
            "scope":"repo read:user repo",
            "account_id":"acct_123"
        }"#;
        let token = parse_token_response(body, 1_000).unwrap();
        assert_eq!(token.expires_at, Some(4_600));
        assert_eq!(token.scopes, vec!["read:user", "repo"]);
        assert_eq!(token.provider_account_id.as_deref(), Some("acct_123"));
        assert!(token.is_expired(4_540, 60));
        assert!(!format!("{token:?}").contains("access-secret"));
        assert!(!format!("{token:?}").contains("refresh-secret"));
        let metadata = token.metadata();
        let serialized = serde_json::to_string(&metadata).unwrap();
        assert!(!serialized.contains("secret"));
    }

    #[test]
    fn token_response_rejects_missing_or_invalid_access_token() {
        assert!(matches!(
            parse_token_response(r#"{"token_type":"Bearer"}"#, 0),
            Err(OAuthError::InvalidTokenResponse(_))
        ));
        assert!(matches!(
            parse_token_response(r#"{"access_token":"a\nsecret"}"#, 0),
            Err(OAuthError::InvalidCallback(_))
        ));
    }

    #[test]
    fn provider_config_rejects_insecure_non_loopback_endpoints_and_missing_env() {
        let error = ProviderOAuthConfig::from_metadata(
            "x",
            OAuthProviderMetadata {
                authorization_endpoint: Some("http://evil.example/authorize".to_string()),
                token_endpoint: Some("https://example/token".to_string()),
                ..OAuthProviderMetadata::default()
            },
            "id",
            None,
            "https://app.example/callback",
        )
        .unwrap_err();
        assert!(matches!(error, OAuthError::InvalidConfig(_)));

        let error = ProviderOAuthConfig::from_env("definitely_missing_provider").unwrap_err();
        assert!(error
            .message()
            .contains("UNVERIFIED — CONFIGURATION REQUIRED"));
    }

    #[test]
    fn errors_never_echo_codes_or_tokens() {
        let error = parse_error_response(
            400,
            r#"{"error":"invalid_grant","error_description":"code=secret-code access_token=secret-token"}"#,
        );
        let message = error.message();
        assert!(!message.contains("secret-code"));
        assert!(!message.contains("secret-token"));
        assert_eq!(message, "OAuth token request failed (400, invalid_grant).");
    }
}
