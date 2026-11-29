//! Account session and billing, for the desktop app.
//!
//! Sign-in happens on ProofStack's website. This module opens the site with a
//! one-time loopback callback. The browser returns only a short-lived random
//! handoff code to localhost; Rust exchanges that code directly with the site,
//! validates the returned session against the account endpoint, and stores the
//! tokens in the platform's native secure credential store. Supabase tokens
//! never travel in the browser URL or through the renderer.
//!
//! What "paid" means is answered by the website: only it can talk to Stripe,
//! so `auth_refresh` presents the session's access token to
//! `{site}/api/desktop/session` and stores what comes back. Only a plan the
//! site positively names Pro unlocks the app; everything else reads as free.
//!
//! Supabase access tokens expire (about an hour). A refresh uses the stored
//! refresh token against the same auth server, so a signed-in machine stays
//! signed in across launches without ever showing a form again.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine;

use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

/// The Supabase project that owns ProofStack accounts. The publishable key is
/// public by design — it is what the site ships to every browser — so both
/// values live here and can be overridden for development with
/// `PROOFSTACK_SUPABASE_URL` / `PROOFSTACK_SUPABASE_KEY`.
const SUPABASE_URL_DEFAULT: &str = "https://wqikzxjrwugdwghpqfdp.supabase.co";
const SUPABASE_KEY_DEFAULT: &str = "sb_publishable_rrDXZZInT8TOxrE-Zl1xtQ_0ioiPFhc";
const SUPABASE_URL_ENV: &str = "PROOFSTACK_SUPABASE_URL";
const SUPABASE_KEY_ENV: &str = "PROOFSTACK_SUPABASE_KEY";

/// The site answers the one question Supabase cannot: is this account paid?
const SITE_URL_ENV: &str = "PROOFSTACK_SITE_URL";
/// Every build can reach the hosted account and subscription service without
/// requiring a separate website process. Set `PROOFSTACK_SITE_URL` when a
/// developer is intentionally using a local or staging site.
const SITE_URL_DEFAULT: &str = "https://proofstack.org";

/// Bounds for every outbound call. Sign-in blocks the form; the refresh runs
/// behind a paywall poll. Tight enough that a failure feels like an error
/// rather than a hang.
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const AUTH_SESSION_CREDENTIAL_ID: &str = "auth.session";
const BROWSER_AUTH_TTL: Duration = Duration::from_secs(30 * 60);
const BROWSER_AUTH_MAX_BODY: usize = 64 * 1024;
const BROWSER_AUTH_MAX_HEADERS: usize = 16 * 1024;

/// Emitted after the stored session changes — sign-in, refresh, sign-out.
/// The payload is the same view `auth_session` returns.
pub const EVENT_SESSION_CHANGED: &str = "auth-changed";

/*
 * The plan vocabulary. The site owns the names; the app only ever needs to
 * answer one question — "is this account paid?" — so everything it cannot
 * positively recognise as Pro reads as free. An unknown plan must never
 * unlock the app.
 */

pub const PLAN_PRO: &str = "pro";
pub const PLAN_FREE: &str = "free";

/// The session as it is stored on disk and held in memory. Both tokens are
/// Supabase's; the plan is the site's last answer.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StoredSession {
    pub access_token: String,
    pub refresh_token: String,
    pub email: Option<String>,
    pub name: Option<String>,
    pub plan: String,
    /// The verified active subscription cadence; absent in older sessions.
    #[serde(default)]
    pub interval: Option<String>,
}

/// What the renderer sees. No tokens — the webview has no use for them and a
/// leaked token in a devtools session is a real one.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub signed_in: bool,
    pub email: Option<String>,
    pub name: Option<String>,
    pub plan: String,
    pub interval: Option<String>,
}

impl SessionView {
    pub fn signed_out() -> Self {
        Self {
            signed_in: false,
            email: None,
            name: None,
            plan: PLAN_FREE.into(),
            interval: None,
        }
    }

    pub fn from_stored(stored: &StoredSession) -> Self {
        Self {
            signed_in: true,
            email: stored.email.clone(),
            name: stored.name.clone(),
            plan: stored.plan.clone(),
            interval: stored.interval.clone(),
        }
    }
}

pub struct AuthState {
    session: Mutex<Option<StoredSession>>,
    changes: Mutex<()>,
    refresh: tokio::sync::Mutex<()>,
    /// Server-verified, process-local lease. Never loaded from disk or IPC.
    verified_pro: Mutex<Option<(String, std::time::Instant)>>,
    /// `None` is a valid loaded state: it means this machine has no account
    /// yet. Keep that distinct from "not looked up" so a fresh launch does
    /// not query the secure credential store repeatedly while the signed-out
    /// gate renders.
    loaded: Mutex<bool>,
    /// One in-flight Keychain read. Must not be the `loaded` flag: that flag
    /// is taken again by the read's own bookkeeping, and holding it across
    /// `SecItemCopyMatching` deadlocks the main thread when the WebView's
    /// first `auth_session` arrives on the URL-scheme handler.
    load_gate: Mutex<()>,
    /// Nonce for the one browser sign-in currently waiting on the loopback
    /// callback. It is process-local and consumed before a session is stored.
    browser_auth: Mutex<Option<String>>,
}

impl Default for AuthState {
    fn default() -> Self {
        Self {
            session: Mutex::new(None),
            changes: Mutex::new(()),
            refresh: tokio::sync::Mutex::new(()),
            verified_pro: Mutex::new(None),
            loaded: Mutex::new(false),
            load_gate: Mutex::new(()),
            browser_auth: Mutex::new(None),
        }
    }
}

/// Where legacy session files may be found during one-time migration.
/// Published from setup, the way the plugin registry and usage capture publish
/// theirs.
static STATE_ROOT: OnceLock<PathBuf> = OnceLock::new();

pub fn publish_root(root: &std::path::Path) {
    let _ = STATE_ROOT.set(root.to_path_buf());
}

fn session_file() -> Option<PathBuf> {
    STATE_ROOT.get().map(|root| root.join("auth-session.json"))
}

/// One Keychain (or test) read, shared by every caller.
///
/// `loaded` is not held across `read`. Callers — including the read itself —
/// take that flag to see whether the lookup already finished. Holding it for
/// the duration of the read is what wedged startup: the WebView's main thread
/// blocked on the flag while `SecItemCopyMatching` waited for that same thread.
fn load_once<T>(
    loaded: &Mutex<bool>,
    gate: &Mutex<()>,
    slot: &Mutex<Option<T>>,
    read: impl FnOnce() -> Option<T>,
) {
    if *loaded.lock().unwrap_or_else(|error| error.into_inner()) {
        return;
    }
    let _gate = gate.lock().unwrap_or_else(|error| error.into_inner());
    if *loaded.lock().unwrap_or_else(|error| error.into_inner()) {
        return;
    }
    let value = read();
    *slot.lock().unwrap_or_else(|error| error.into_inner()) = value;
    // A missing or unavailable vault is still a completed lookup for this
    // process. Retrying it from every render path is what turns one
    // first-run authorisation into a prompt loop.
    *loaded.lock().unwrap_or_else(|error| error.into_inner()) = true;
}

impl AuthState {
    pub fn access_token(&self) -> Option<String> {
        self.load();
        self.session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.access_token.clone()))
    }

    /// Access token for a desktop relay handshake.
    ///
    /// The relay websocket only presents the JWT at authenticate time. A
    /// Worker deploy or network drop then reconnects with whatever token was
    /// captured at process start, which is often already expired. Refresh
    /// first so Desktop can rejoin the DeviceRoom.
    pub async fn relay_access_token(app: &AppHandle) -> Option<String> {
        let state = app.state::<AuthState>();
        let _refresh = state.refresh.lock().await;
        state.load();
        let stored = state.session.lock().ok().and_then(|slot| slot.clone())?;
        if access_token_unexpired(&stored.access_token, 60) {
            return Some(stored.access_token);
        }
        let refresh = stored.refresh_token.clone();
        let granted = tauri::async_runtime::spawn_blocking(move || refresh_grant(&refresh))
            .await
            .ok()
            .and_then(Result::ok);
        if let Some(granted) = granted {
            let token = granted.access_token.clone();
            let _ = state.store_current(
                &stored.access_token,
                StoredSession {
                    access_token: granted.access_token,
                    refresh_token: granted.refresh_token,
                    email: granted.email.or(stored.email),
                    name: granted.name.or(stored.name),
                    plan: stored.plan,
                    interval: stored.interval,
                },
            );
            return Some(token);
        }
        state
            .session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|session| session.access_token.clone()))
    }

    /// Reads the stored session into memory, once. A value that cannot be read
    /// is treated as signed out — the app asks again rather than guessing.
    fn load(&self) {
        load_once(&self.loaded, &self.load_gate, &self.session, || {
            let credential_store = MacOsKeychainCredentialStore;
            let stored_session = credential_store
                .read_vault_only(AUTH_SESSION_CREDENTIAL_ID)
                .ok()
                .flatten()
                .and_then(|raw| serde_json::from_str::<StoredSession>(&raw).ok());
            stored_session.or_else(|| {
                // One-time migration for installations created before auth moved
                // into the native vault. The legacy file is removed only after the
                // secure copy succeeds; new sign-ins are never written there.
                let path = session_file()?;
                let raw = std::fs::read_to_string(&path).ok()?;
                let stored = serde_json::from_str::<StoredSession>(&raw).ok()?;
                // Keep the legacy copy until the secure migration actually
                // succeeds. Removing it after a denied Keychain write would turn a
                // recoverable migration into an avoidable sign-out on the next
                // launch.
                if credential_store
                    .save(AUTH_SESSION_CREDENTIAL_ID, &raw)
                    .is_ok()
                {
                    let _ = std::fs::remove_file(path);
                }
                Some(stored)
            })
        });
    }

    fn view(&self) -> SessionView {
        self.load();
        match self.session.lock() {
            Ok(slot) => slot
                .as_ref()
                .map(SessionView::from_stored)
                .unwrap_or_else(SessionView::signed_out),
            Err(_) => SessionView::signed_out(),
        }
    }

    fn store(&self, stored: StoredSession) -> Result<SessionView, String> {
        let _change = self
            .changes
            .lock()
            .map_err(|_| "Account state unavailable.")?;
        self.store_locked(stored)
    }

    fn store_current(&self, token: &str, stored: StoredSession) -> Result<SessionView, String> {
        let _change = self
            .changes
            .lock()
            .map_err(|_| "Account state unavailable.")?;
        if self.access_token().as_deref() != Some(token) {
            return Err("The signed-in account changed. Please try again.".into());
        }
        self.store_locked(stored)
    }

    fn store_locked(&self, stored: StoredSession) -> Result<SessionView, String> {
        self.invalidate_pro();
        let raw = serde_json::to_string(&stored)
            .map_err(|_| "The account session could not be encoded securely.".to_string())?;
        MacOsKeychainCredentialStore
            .save(AUTH_SESSION_CREDENTIAL_ID, &raw)
            .map_err(|error| error.message())?;
        // Do not leave a legacy plaintext token file behind even if the
        // Secure credential storage is unavailable. Sign-in must not appear successful if the
        // session could not survive the next launch.
        if let Some(path) = session_file() {
            let _ = std::fs::remove_file(path);
        }
        if let Ok(mut slot) = self.session.lock() {
            *slot = Some(stored);
        }
        if let Ok(mut loaded) = self.loaded.lock() {
            *loaded = true;
        }
        Ok(self.view())
    }

    fn clear(&self) -> SessionView {
        let Ok(_change) = self.changes.lock() else {
            return SessionView::signed_out();
        };
        self.invalidate_pro();
        if let Ok(mut pending) = self.browser_auth.lock() {
            *pending = None;
        }
        let _ = MacOsKeychainCredentialStore.remove(AUTH_SESSION_CREDENTIAL_ID);
        if let Some(path) = session_file() {
            let _ = std::fs::remove_file(path);
        }
        if let Ok(mut slot) = self.session.lock() {
            *slot = None;
        }
        if let Ok(mut loaded) = self.loaded.lock() {
            *loaded = true;
        }
        SessionView::signed_out()
    }

    fn invalidate_pro(&self) {
        if let Ok(mut lease) = self.verified_pro.lock() {
            *lease = None;
        }
    }

    fn begin_browser_auth(&self, state: String) {
        if let Ok(mut pending) = self.browser_auth.lock() {
            *pending = Some(state);
        }
    }

    fn browser_auth_matches(&self, expected: &str) -> bool {
        self.browser_auth
            .lock()
            .ok()
            .is_some_and(|pending| pending.as_deref() == Some(expected))
    }

    fn take_browser_auth(&self, expected: &str) -> bool {
        let Ok(mut pending) = self.browser_auth.lock() else {
            return false;
        };
        if pending.as_deref() != Some(expected) {
            return false;
        }
        *pending = None;
        true
    }

    fn clear_browser_auth_if(&self, expected: &str) {
        if let Ok(mut pending) = self.browser_auth.lock() {
            if pending.as_deref() == Some(expected) {
                *pending = None;
            }
        }
    }

    pub fn has_verified_pro(&self) -> bool {
        let token = self.access_token();
        self.verified_pro.lock().ok().is_some_and(|lease| {
            lease.as_ref().is_some_and(|(verified_token, at)| {
                token.as_ref() == Some(verified_token) && at.elapsed() < Duration::from_secs(60)
            })
        })
    }
}

fn supabase_url() -> String {
    configured_endpoint(
        SUPABASE_URL_DEFAULT,
        std::env::var(SUPABASE_URL_ENV).ok(),
        cfg!(debug_assertions),
    )
}

fn supabase_key() -> String {
    configured_endpoint(
        SUPABASE_KEY_DEFAULT,
        std::env::var(SUPABASE_KEY_ENV).ok(),
        cfg!(debug_assertions),
    )
}

/// All application IPC is paid unless explicitly needed for account access or stopping work.
fn command_without_pro(command: &str) -> bool {
    matches!(
        command,
        "auth_session"
            | "auth_sign_in"
            | "auth_refresh"
            | "auth_sign_out"
            | "auth_open_checkout"
            | "auth_open_sign_in"
            | "auth_open_sign_up"
            | "auth_open_reset"
            | "stop_runtime_session"
            | "interrupt_runtime_session"
            | "agent_chat_stop"
            | "computer_use_stop_session"
            | "cancel_proofcheck_scan"
            | "cancel_proofcheck_run"
            | "cancel_automation_run"
            | "remote_access_disable"
            | "hide_browser_view"
            | "close_browser_view"
    )
}

pub async fn require_pro(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AuthState>();
    if state.has_verified_pro() {
        return Ok(());
    }
    let _refresh = state.refresh.lock().await;
    if state.has_verified_pro() {
        return Ok(());
    }
    refresh_with_retry(app).await?;
    if state.has_verified_pro() {
        Ok(())
    } else {
        Err(
            "An active ProofStack Pro subscription is required. Sign in or refresh your plan."
                .into(),
        )
    }
}

pub fn protect_handler<F>(
    handler: F,
) -> impl Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static
where
    F: Fn(tauri::ipc::Invoke<tauri::Wry>) -> bool + Send + Sync + 'static,
{
    let handler = std::sync::Arc::new(handler);
    move |invoke| {
        if command_without_pro(invoke.message.command()) {
            return handler(invoke);
        }
        let app = invoke.message.webview().app_handle().clone();
        let handler = handler.clone();
        tauri::async_runtime::spawn(async move {
            match require_pro(&app).await {
                Ok(()) => {
                    handler(invoke);
                }
                Err(error) => invoke.resolver.reject(error),
            }
        });
        true
    }
}

/// The site root, honouring the development override.
pub fn site_url() -> String {
    configured_endpoint(
        SITE_URL_DEFAULT,
        std::env::var(SITE_URL_ENV).ok(),
        cfg!(debug_assertions),
    )
}

fn configured_endpoint(default: &str, override_url: Option<String>, development: bool) -> String {
    if development {
        override_url.unwrap_or_else(|| default.into())
    } else {
        default.into()
    }
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|cause| format!("ProofStack could not reach the network: {cause}"))
}

/*
 * Commands. They are the whole account surface: read the stored session,
 * open the site's browser sign-in/sign-up/reset pages, retain the legacy
 * password grant for existing clients, re-check the plan, open checkout, and
 * sign out.
 */

/// The stored session, without touching the network. What the app paints
/// first, before the site is asked to confirm it.
///
/// Async, and the Keychain read runs on the blocking pool. The WebView asks
/// for this from the custom-protocol handler, which is the main thread. A
/// synchronous read there never returns: Keychain waits for that same thread
/// to keep pumping its run loop, the window stays on the native title bar,
/// and every later screen — including a retried module import — is stuck
/// behind the unanswered request.
#[tauri::command]
pub async fn auth_session(app: AppHandle) -> SessionView {
    tauri::async_runtime::spawn_blocking(move || app.state::<AuthState>().view())
        .await
        .unwrap_or_else(|_| SessionView::signed_out())
}

/// Signs a password in at Supabase and stores what comes back.
///
/// Every failure is an `Err` whose text is meant for the form's error line:
/// a wrong password says so, an unconfirmed address says where the code is.
#[tauri::command]
pub async fn auth_sign_in(
    app: AppHandle,
    email: String,
    password: String,
) -> Result<SessionView, String> {
    let email = email.trim().to_string();
    if email.is_empty() || password.is_empty() {
        return Err("Enter your email and password.".into());
    }
    let granted = tauri::async_runtime::spawn_blocking(move || password_grant(&email, &password))
        .await
        .map_err(|cause| format!("The sign-in could not run: {cause}"))??;

    let state = app.state::<AuthState>();
    let stored = StoredSession {
        access_token: granted.access_token,
        refresh_token: granted.refresh_token,
        email: granted.email,
        name: granted.name,
        plan: PLAN_FREE.into(),
        interval: None,
    };
    state.store(stored)?;
    let _ = crate::restart_remote_relay(&app);

    // The plan check is best-effort here: the account is real either way,
    // and a site that cannot be reached right now is what the paywall's
    // polling is for. It is a blocking client, so it runs on the blocking
    // pool like every other call site — on the async worker it would take
    // the whole command (and the sign-in answer) down with it.
    let _ = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || refresh_plan(&app)
    })
    .await;
    Ok(state.view())
}

/// Asks the site who this session is and whether it has paid, refreshing the
/// Supabase session first if the site says the token has expired.
///
/// A session the site rejects — after every refresh attempt — ends here, and
/// the app returns to the sign-in form. A site that cannot be reached is an
/// `Err`: the stored session stands, and the caller decides whether that is
/// fatal.
#[tauri::command]
pub async fn auth_refresh(app: AppHandle) -> Result<SessionView, String> {
    let state = app.state::<AuthState>();
    let _refresh = state.refresh.lock().await;
    let view = refresh_with_retry(&app).await?;
    let _ = crate::restart_remote_relay(&app);
    Ok(view)
}

/// Opens the site's checkout for the chosen cycle and returns nothing; the
/// browser does the rest. The site identifies the account from the bearer
/// token, so the browser itself never needs to be signed in.
#[tauri::command]
pub async fn auth_open_checkout(app: AppHandle, cycle: String) -> Result<(), String> {
    let cycle = normalize_cycle(&cycle);
    let url = checkout_url_with_retry(&app, &cycle).await?;
    open_in_browser(&app, &url)
}

/// The site's sign-in page. A short-lived local callback lets the website
/// hand the completed browser session to this running app without putting
/// access or refresh tokens in a URL, browser history, or referrer.
#[tauri::command]
pub fn auth_open_sign_in(app: AppHandle) -> Result<(), String> {
    open_browser_auth(&app, "sign-in")
}

/// The site's create-account page. Account creation stays on the web; this
/// is the door to it.
#[tauri::command]
pub fn auth_open_sign_up(app: AppHandle) -> Result<(), String> {
    open_browser_auth(&app, "sign-up")
}

/// The site's password-reset page, for the "Forgot password?" link.
#[tauri::command]
pub fn auth_open_reset(app: AppHandle) -> Result<(), String> {
    open_in_browser(&app, &format!("{}/forgot-password", site_url()))
}

/// Forgets the session on this machine and tells Supabase to revoke the
/// token. The account itself, and any subscription on it, survive this.
#[tauri::command]
pub async fn auth_sign_out(app: AppHandle) -> SessionView {
    app.state::<crate::remote::supervisor::RemoteAccessController>()
        .shutdown_relay();
    let state = app.state::<AuthState>();
    state.load();
    let access = state
        .session
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref().map(|s| s.access_token.clone()));
    if let Some(access) = access {
        // Revoking is courtesy, not a requirement: the local file is the
        // truth of "signed out on this machine".
        let _ = tauri::async_runtime::spawn_blocking(move || supabase_logout(&access)).await;
    }
    let view = state.clear();
    let _ = app.emit(EVENT_SESSION_CHANGED, view.clone());
    view
}

fn open_in_browser(app: &AppHandle, url: &str) -> Result<(), String> {
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|cause| format!("ProofStack could not open your browser: {cause}"))
}

fn open_browser_auth(app: &AppHandle, page: &str) -> Result<(), String> {
    let (state, url) = start_browser_auth(app, page)?;
    if let Err(error) = open_in_browser(app, &url) {
        app.state::<AuthState>().clear_browser_auth_if(&state);
        return Err(error);
    }
    Ok(())
}

fn start_browser_auth(app: &AppHandle, page: &str) -> Result<(String, String), String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|cause| format!("ProofStack could not start the sign-in handoff: {cause}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|cause| format!("ProofStack could not prepare the sign-in handoff: {cause}"))?;
    let port = listener
        .local_addr()
        .map_err(|cause| format!("ProofStack could not read the sign-in handoff port: {cause}"))?
        .port();
    let state = Uuid::new_v4().simple().to_string();
    app.state::<AuthState>().begin_browser_auth(state.clone());

    let expected_state = state.clone();
    let listener_app = app.clone();
    if std::thread::Builder::new()
        .name("browser-auth-callback".into())
        .spawn(move || run_browser_auth_listener(listener, listener_app, expected_state))
        .is_err()
    {
        app.state::<AuthState>().clear_browser_auth_if(&state);
        return Err("ProofStack could not start the sign-in handoff.".into());
    }

    let callback = format!("http://127.0.0.1:{port}/auth/callback");
    let url = browser_auth_handoff_url(&site_url(), page, &callback, &state)?;
    Ok((state, url))
}

/// Sign-in/sign-up URL the system browser opens. Callback and state are
/// sibling query params so an OAuth provider that decodes `next` once cannot
/// drop `state` into a neighbouring parameter.
fn browser_auth_handoff_url(
    site: &str,
    page: &str,
    callback: &str,
    state: &str,
) -> Result<String, String> {
    let mut url = reqwest::Url::parse(&format!(
        "{}/{}",
        site.trim_end_matches('/'),
        page.trim_start_matches('/')
    ))
    .map_err(|cause| format!("ProofStack's account page is invalid: {cause}"))?;
    url.query_pairs_mut()
        .append_pair("next", "/desktop/complete")
        .append_pair("callback", callback)
        .append_pair("state", state);
    Ok(url.to_string())
}

struct BrowserHttpRequest {
    method: String,
    path: String,
    query: Option<String>,
    origin: Option<String>,
    body: Vec<u8>,
}

#[derive(Deserialize)]
struct BrowserAuthPayload {
    state: String,
    access_token: String,
    refresh_token: String,
}

#[derive(Deserialize)]
struct BrowserHandoffExchange {
    access_token: String,
    refresh_token: String,
}

fn run_browser_auth_listener(listener: TcpListener, app: AppHandle, expected_state: String) {
    let deadline = Instant::now() + BROWSER_AUTH_TTL;
    while Instant::now() < deadline {
        if !app
            .state::<AuthState>()
            .browser_auth_matches(&expected_state)
        {
            return;
        }

        match listener.accept() {
            Ok((stream, _)) => {
                if handle_browser_auth_connection(stream, &app, &expected_state) {
                    return;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(_) => return,
        }
    }
    app.state::<AuthState>()
        .clear_browser_auth_if(&expected_state);
}

/// Returns true when this callback consumed the pending flow and the listener
/// can exit. Malformed or cross-origin requests are ignored so they cannot
/// cancel a legitimate browser flow.
fn handle_browser_auth_connection(
    mut stream: TcpStream,
    app: &AppHandle,
    expected_state: &str,
) -> bool {
    let request = match read_browser_request(&mut stream) {
        Ok(request) => request,
        Err(_) => return false,
    };
    let origin = request.origin.as_deref();
    let allowed_origin = site_origin();

    if request.method == "GET" && request.path == "/auth/callback" {
        let Some(query) = request.query.as_deref() else {
            write_browser_html_response(&mut stream, 400, "Sign-in link is incomplete.");
            return false;
        };
        let params = reqwest::Url::parse(&format!("http://localhost/?{query}"));
        let Ok(params) = params else {
            write_browser_html_response(&mut stream, 400, "Sign-in link is invalid.");
            return false;
        };
        let code = params
            .query_pairs()
            .find_map(|(key, value)| (key == "code").then(|| value.into_owned()))
            .unwrap_or_default();
        let state = params
            .query_pairs()
            .find_map(|(key, value)| (key == "state").then(|| value.into_owned()))
            .unwrap_or_default();
        if state != expected_state
            || code.len() != 64
            || !code.chars().all(|c| c.is_ascii_hexdigit())
        {
            write_browser_html_response(
                &mut stream,
                400,
                "This sign-in link is invalid or expired.",
            );
            return false;
        }
        if !app.state::<AuthState>().take_browser_auth(expected_state) {
            write_browser_html_response(
                &mut stream,
                409,
                "This sign-in request is no longer active.",
            );
            return true;
        }
        let result = exchange_browser_handoff(&code, expected_state)
            .and_then(|payload| accept_browser_session(app, payload));
        match result {
            Ok(_) => write_browser_html_response(
                &mut stream,
                200,
                "You’re signed in. You can close this tab and return to ProofStack.",
            ),
            Err(error) => {
                #[cfg(debug_assertions)]
                eprintln!("[proofstack auth] browser handoff failed: {error}");
                write_browser_html_response(
                    &mut stream,
                    502,
                    "ProofStack could not verify this sign-in. Return to the app and try again.",
                )
            }
        }
        return true;
    }

    if request.method == "OPTIONS" {
        if origin != allowed_origin.as_deref() {
            write_browser_response(&mut stream, 403, "{}", None);
            return false;
        }
        write_browser_response(&mut stream, 204, "", origin);
        return false;
    }

    if request.method != "POST" || request.path != "/auth/callback" {
        write_browser_response(&mut stream, 404, "{}", origin);
        return false;
    }
    if origin != allowed_origin.as_deref() {
        write_browser_response(&mut stream, 403, "{}", None);
        return false;
    }

    let payload: BrowserAuthPayload = match serde_json::from_slice(&request.body) {
        Ok(payload) => payload,
        Err(_) => {
            write_browser_response(
                &mut stream,
                400,
                r#"{"ok":false,"error":"Invalid sign-in handoff."}"#,
                origin,
            );
            return false;
        }
    };
    if payload.state != expected_state {
        write_browser_response(
            &mut stream,
            400,
            r#"{"ok":false,"error":"Expired sign-in handoff."}"#,
            origin,
        );
        return false;
    }
    if !app.state::<AuthState>().take_browser_auth(expected_state) {
        write_browser_response(
            &mut stream,
            409,
            r#"{"ok":false,"error":"Sign-in handoff is no longer active."}"#,
            origin,
        );
        return true;
    }

    let result = accept_browser_session(app, payload);
    match result {
        Ok(_) => write_browser_response(&mut stream, 200, r#"{"ok":true}"#, origin),
        Err(_) => write_browser_response(
            &mut stream,
            502,
            r#"{"ok":false,"error":"ProofStack could not verify this sign-in."}"#,
            origin,
        ),
    }
    true
}

fn read_browser_request(stream: &mut TcpStream) -> Result<BrowserHttpRequest, String> {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|cause| cause.to_string())?;
    let mut bytes = Vec::with_capacity(4096);
    let header_end = loop {
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).map_err(|cause| cause.to_string())?;
        if read == 0 {
            return Err("The callback closed before sending a request.".into());
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() > BROWSER_AUTH_MAX_HEADERS + BROWSER_AUTH_MAX_BODY {
            return Err("The callback request is too large.".into());
        }
        if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            let end = position + 4;
            if end > BROWSER_AUTH_MAX_HEADERS {
                return Err("The callback headers are too large.".into());
            }
            break end;
        }
        if bytes.len() > BROWSER_AUTH_MAX_HEADERS {
            return Err("The callback headers are too large.".into());
        }
    };

    let header_text = std::str::from_utf8(&bytes[..header_end - 4])
        .map_err(|_| "The callback headers are invalid.".to_string())?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines
        .next()
        .ok_or_else(|| "The callback request line is missing.".to_string())?;
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts
        .next()
        .ok_or_else(|| "The callback method is missing.".to_string())?
        .to_string();
    let target = request_parts
        .next()
        .ok_or_else(|| "The callback path is missing.".to_string())?;
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), Some(query.to_string())),
        None => (target.to_string(), None),
    };
    let mut origin = None;
    let mut content_length = 0_usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("origin") {
            origin = Some(value.trim().to_string());
        } else if name.eq_ignore_ascii_case("content-length") {
            content_length = value
                .trim()
                .parse()
                .map_err(|_| "The callback length is invalid.".to_string())?;
        }
    }
    if content_length > BROWSER_AUTH_MAX_BODY {
        return Err("The callback body is too large.".into());
    }
    let wanted = header_end + content_length;
    while bytes.len() < wanted {
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).map_err(|cause| cause.to_string())?;
        if read == 0 {
            return Err("The callback body is incomplete.".into());
        }
        bytes.extend_from_slice(&chunk[..read]);
        if bytes.len() > wanted {
            break;
        }
    }
    Ok(BrowserHttpRequest {
        method,
        path,
        query,
        origin,
        body: bytes[header_end..wanted].to_vec(),
    })
}

fn site_origin() -> Option<String> {
    let url = reqwest::Url::parse(&site_url()).ok()?;
    let host = url.host_str()?;
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let port = url
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Some(format!("{}://{host}{port}", url.scheme()))
}

fn write_browser_response(stream: &mut TcpStream, status: u16, body: &str, origin: Option<&str>) {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let cors = origin
        .filter(|value| site_origin().as_deref() == Some(*value))
        .map(|value| format!("Access-Control-Allow-Origin: {value}\r\nVary: Origin\r\n"))
        .unwrap_or_default();
    let preflight = if status == 204 {
        "Access-Control-Allow-Methods: POST, OPTIONS\r\nAccess-Control-Allow-Headers: content-type\r\nAccess-Control-Allow-Private-Network: true\r\nAccess-Control-Max-Age: 600\r\n"
    } else {
        ""
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n{cors}{preflight}\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn write_browser_html_response(stream: &mut TcpStream, status: u16, message: &str) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        409 => "Conflict",
        502 => "Bad Gateway",
        _ => "Error",
    };
    let escaped = message
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;");
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>ProofStack sign-in</title></head><body style=\"font-family:system-ui;background:#111;color:#eee;display:grid;place-items:center;min-height:100vh;margin:0\"><main style=\"max-width:520px;padding:32px;text-align:center\"><h1>ProofStack</h1><p>{escaped}</p></main></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn exchange_browser_handoff(code: &str, state: &str) -> Result<BrowserAuthPayload, String> {
    let client = http_client()?;
    let response = client
        .post(format!("{}/api/desktop/handoff/exchange", site_url()))
        .json(&serde_json::json!({ "code": code, "state": state }))
        .send()
        .map_err(|cause| format!("Could not complete the browser sign-in: {cause}"))?;
    let status = response.status();
    let body = response
        .text()
        .map_err(|cause| format!("The browser sign-in returned an unreadable answer: {cause}"))?;
    if !status.is_success() {
        return Err(format!(
            "The browser sign-in handoff was rejected ({status})."
        ));
    }
    let reply: BrowserHandoffExchange = serde_json::from_str(&body)
        .map_err(|cause| format!("The browser sign-in returned invalid data: {cause}"))?;
    Ok(BrowserAuthPayload {
        state: state.to_string(),
        access_token: reply.access_token,
        refresh_token: reply.refresh_token,
    })
}

fn accept_browser_session(
    app: &AppHandle,
    payload: BrowserAuthPayload,
) -> Result<SessionView, String> {
    if payload.access_token.is_empty() || payload.refresh_token.is_empty() {
        return Err("The browser did not return a complete session.".into());
    }

    // Authentication and entitlement are deliberately separate. A temporary
    // Stripe/site failure must never turn a valid account sign-in into a failed
    // sign-in. First ask Supabase directly whether the access token represents a
    // real user. Only after that session is safely stored do we ask the website
    // whether it is Pro. Until the site positively says `pro`, the session is
    // stored as free and every premium command remains locked.
    let (access_token, refresh_token, identity) = match verify_access_token(&payload.access_token) {
        Ok(identity) => (payload.access_token, payload.refresh_token, identity),
        Err(error) if error == "SESSION_REJECTED" => {
            let granted = refresh_grant(&payload.refresh_token)?;
            let identity = verify_access_token(&granted.access_token).map_err(|error| {
                if error == "SESSION_REJECTED" {
                    "The browser session was rejected.".to_string()
                } else {
                    error
                }
            })?;
            (granted.access_token, granted.refresh_token, identity)
        }
        Err(error) => return Err(error),
    };

    let state = app.state::<AuthState>();
    let signed_in = state.store(StoredSession {
        access_token,
        refresh_token,
        email: identity.email,
        name: identity.name,
        plan: PLAN_FREE.into(),
        interval: None,
    })?;

    // Plan verification is best-effort at this exact moment. `refresh_plan`
    // grants the short process-local Pro lease only after the website verifies
    // an active Pro subscription. If it is unavailable, keep the authenticated
    // account as free and let the paywall's normal polling retry.
    let view = match refresh_plan(app) {
        Ok(view) => view,
        Err(error) => {
            #[cfg(debug_assertions)]
            eprintln!("[proofstack auth] signed in, but initial plan verification failed: {error}");
            let _ = app.emit(EVENT_SESSION_CHANGED, signed_in.clone());
            signed_in
        }
    };
    let _ = crate::restart_remote_relay(app);
    Ok(view)
}

/*
 * The Supabase auth client.
 */

struct Granted {
    access_token: String,
    refresh_token: String,
    email: Option<String>,
    name: Option<String>,
}

/// The slice of a GoTrue session response this app keeps.
#[derive(Deserialize)]
struct GoTrueSession {
    access_token: String,
    refresh_token: String,
    #[serde(default)]
    user: Option<GoTrueUser>,
}

#[derive(Deserialize)]
struct GoTrueUser {
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    user_metadata: Option<GoTrueMetadata>,
}

#[derive(Deserialize)]
struct GoTrueMetadata {
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug)]
struct VerifiedIdentity {
    email: Option<String>,
    name: Option<String>,
}

/// Verify an access token against Supabase without involving Stripe or the
/// website's entitlement endpoint. This answers only "is this a real signed-in
/// ProofStack account?" so a billing outage cannot break authentication.
fn verify_access_token(access_token: &str) -> Result<VerifiedIdentity, String> {
    let client = http_client()?;
    let response = client
        .get(format!("{}/auth/v1/user", supabase_url()))
        .header("apikey", supabase_key())
        .bearer_auth(access_token)
        .send()
        .map_err(|cause| format!("Could not verify the signed-in account: {cause}"))?;
    let status = response.status();
    let body = response
        .text()
        .map_err(|cause| format!("The sign-in service returned an unreadable account: {cause}"))?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err("SESSION_REJECTED".into());
    }
    if !status.is_success() {
        return Err(format!(
            "The sign-in service answered {} while verifying the account.",
            status.as_u16()
        ));
    }
    let user: GoTrueUser = serde_json::from_str(&body)
        .map_err(|cause| format!("The sign-in service returned an unreadable account: {cause}"))?;
    let name = user
        .user_metadata
        .and_then(|metadata| metadata.full_name.or(metadata.name));
    Ok(VerifiedIdentity {
        email: user.email,
        name,
    })
}

fn granted_from(session: GoTrueSession) -> Granted {
    let (email, name) = session
        .user
        .map(|user| {
            let name = user
                .user_metadata
                .and_then(|meta| meta.full_name.or(meta.name));
            (user.email, name)
        })
        .unwrap_or((None, None));
    Granted {
        access_token: session.access_token,
        refresh_token: session.refresh_token,
        email,
        name,
    }
}

/// Reads a GoTrue error body into the line the form should show. The API has
/// shipped two shapes over time — `msg` and `error_description` — and both
/// are accepted, because a sign-in form that answers "unknown error" to a
/// wrong password has failed at its one job.
fn parse_gotrue_error(body: &str) -> String {
    let value: serde_json::Value = match serde_json::from_str(body) {
        Ok(value) => value,
        Err(_) => return body.trim().to_string(),
    };
    let message = value
        .get("msg")
        .and_then(|msg| msg.as_str())
        .or_else(|| {
            value
                .get("error_description")
                .and_then(|desc| desc.as_str())
        })
        .or_else(|| value.get("error").and_then(|err| err.as_str()))
        .unwrap_or("Sign-in failed. Try again.");
    humanize_auth_error(message).to_string()
}

/// The handful of GoTrue messages a person can act on, in words a person
/// would use. Everything else passes through untouched.
fn humanize_auth_error(message: &str) -> &str {
    let lowered = message.trim().to_ascii_lowercase();
    if lowered.contains("invalid login credentials") {
        "That email and password don't match an account."
    } else if lowered.contains("email not confirmed") {
        "Confirm your email first — the code is in your inbox."
    } else if lowered.contains("rate limit") || lowered.contains("too many requests") {
        "Too many tries. Wait a minute and try again."
    } else {
        message
    }
}

fn password_grant(email: &str, password: &str) -> Result<Granted, String> {
    let client = http_client()?;
    let response = client
        .post(format!(
            "{}/auth/v1/token?grant_type=password",
            supabase_url()
        ))
        .header("apikey", supabase_key())
        .json(&serde_json::json!({ "email": email, "password": password }))
        .send()
        .map_err(|cause| format!("Could not reach the sign-in service: {cause}"))?;

    let status = response.status();
    let body = response
        .text()
        .map_err(|cause| format!("The sign-in service returned an unreadable answer: {cause}"))?;
    if !status.is_success() {
        return Err(parse_gotrue_error(&body));
    }
    let session: GoTrueSession = serde_json::from_str(&body)
        .map_err(|cause| format!("The sign-in service returned an unreadable answer: {cause}"))?;
    Ok(granted_from(session))
}

fn refresh_grant(refresh_token: &str) -> Result<Granted, String> {
    let client = http_client()?;
    let response = client
        .post(format!(
            "{}/auth/v1/token?grant_type=refresh_token",
            supabase_url()
        ))
        .header("apikey", supabase_key())
        .json(&serde_json::json!({ "refresh_token": refresh_token }))
        .send()
        .map_err(|cause| format!("Could not reach the sign-in service: {cause}"))?;

    let status = response.status();
    let body = response
        .text()
        .map_err(|cause| format!("The sign-in service returned an unreadable answer: {cause}"))?;
    if !status.is_success() {
        return Err(parse_gotrue_error(&body));
    }
    let session: GoTrueSession = serde_json::from_str(&body)
        .map_err(|cause| format!("The sign-in service returned an unreadable answer: {cause}"))?;
    Ok(granted_from(session))
}

fn access_token_unexpired(token: &str, leeway_secs: u64) -> bool {
    let Some(payload) = token.split('.').nth(1) else {
        return false;
    };
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.as_bytes())
        .or_else(|_| {
            let mut padded = payload.to_string();
            while padded.len() % 4 != 0 {
                padded.push('=');
            }
            base64::engine::general_purpose::URL_SAFE.decode(padded.as_bytes())
        });
    let Ok(bytes) = decoded else {
        return false;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(exp) = value.get("exp").and_then(serde_json::Value::as_u64) else {
        return false;
    };
    let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
        return false;
    };
    exp > now.as_secs().saturating_add(leeway_secs)
}

fn supabase_logout(access_token: &str) {
    if let Ok(client) = http_client() {
        let _ = client
            .post(format!("{}/auth/v1/logout", supabase_url()))
            .header("apikey", supabase_key())
            .bearer_auth(access_token)
            .send();
    }
}

/*
 * The site client: the plan, and the checkout hand-off.
 */

#[derive(Debug, Default, PartialEq)]
pub struct ParsedAccount {
    pub email: Option<String>,
    pub name: Option<String>,
    pub plan: String,
    pub interval: Option<String>,
}

/// Reads the site's session answer leniently. The documented shape is
/// `{"user":{"email","name"},"plan":"pro"}`; a flat `{"email","plan"}` is
/// accepted too, because a site in a hurry should still work.
pub fn parse_session_response(body: &str) -> Result<ParsedAccount, String> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|cause| format!("not JSON: {cause}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "not an object".to_string())?;
    let user = object.get("user").and_then(|user| user.as_object());
    let read_string = |keys: [&str; 2]| -> Option<String> {
        for key in keys {
            if let Some(found) = object
                .get(key)
                .and_then(|value| value.as_str())
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                return Some(found.to_string());
            }
        }
        None
    };
    let read_user_string = |key: &str| -> Option<String> {
        user.and_then(|user| user.get(key))
            .and_then(|value| value.as_str())
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let raw_plan = object
        .get("plan")
        .and_then(|plan| plan.as_str())
        .or_else(|| {
            user.and_then(|user| user.get("plan"))
                .and_then(|plan| plan.as_str())
        })
        .unwrap_or(PLAN_FREE);
    let raw_interval = object
        .get("interval")
        .and_then(|interval| interval.as_str())
        .or_else(|| {
            object
                .get("billingInterval")
                .and_then(|interval| interval.as_str())
        });
    Ok(ParsedAccount {
        email: read_user_string("email").or_else(|| read_string(["email", "mail"])),
        name: read_user_string("name").or_else(|| read_string(["name", "displayName"])),
        plan: normalize_plan(raw_plan),
        interval: normalize_interval(raw_interval),
    })
}

/// Only a plan the site positively names as Pro unlocks the app. Everything
/// else — free, unknown, a typo three releases from now — reads as free.
pub fn normalize_plan(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed == PLAN_PRO {
        PLAN_PRO.into()
    } else {
        PLAN_FREE.into()
    }
}

fn normalize_interval(raw: Option<&str>) -> Option<String> {
    match raw
        .map(|value| value.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("monthly") | Some("month") => Some("monthly".into()),
        Some("annual") | Some("year") | Some("yearly") => Some("annual".into()),
        _ => None,
    }
}

fn normalize_cycle(raw: &str) -> String {
    if raw.trim().eq_ignore_ascii_case("annual") {
        "annual".into()
    } else {
        "monthly".into()
    }
}

enum PlanAnswer {
    /// Who the session belongs to, as the site sees it right now.
    Account(ParsedAccount),
    /// The site knows the token and says it is no good.
    Rejected,
}

fn fetch_plan(access_token: &str) -> Result<PlanAnswer, String> {
    let client = http_client()?;
    let response = client
        .get(format!("{}/api/desktop/session", site_url()))
        .bearer_auth(access_token)
        .send()
        .map_err(|cause| {
            format!(
                "Could not reach {} to check your account: {cause}",
                site_url()
            )
        })?;
    let status = response.status();
    let body = response
        .text()
        .map_err(|cause| format!("The account check returned an unreadable answer: {cause}"))?;
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Ok(PlanAnswer::Rejected);
    }
    if !status.is_success() {
        return Err(format!(
            "{} answered {} while checking your account.",
            site_url(),
            status.as_u16()
        ));
    }
    Ok(PlanAnswer::Account(parse_session_response(&body)?))
}

/// Runs the site's plan check and stores the answer against the session.
fn refresh_plan(app: &AppHandle) -> Result<SessionView, String> {
    let state = app.state::<AuthState>();
    state.load();
    let Some(stored) = state.session.lock().ok().and_then(|slot| slot.clone()) else {
        return Ok(SessionView::signed_out());
    };
    state.invalidate_pro();
    match fetch_plan(&stored.access_token)? {
        PlanAnswer::Account(account) => {
            let token = stored.access_token.clone();
            let view = state.store_current(
                &token,
                StoredSession {
                    access_token: stored.access_token,
                    refresh_token: stored.refresh_token,
                    email: account.email.or(stored.email),
                    name: account.name.or(stored.name),
                    plan: account.plan,
                    interval: account.interval,
                },
            )?;
            if view.plan == PLAN_PRO {
                if let Ok(mut lease) = state.verified_pro.lock() {
                    *lease = Some((token, std::time::Instant::now()));
                }
            }
            let _ = app.emit(EVENT_SESSION_CHANGED, view.clone());
            Ok(view)
        }
        PlanAnswer::Rejected => Err("SESSION_REJECTED".into()),
    }
}

/// The plan check, with one refresh attempt in between when the site says
/// the access token has expired. This is the whole reason the refresh token
/// is kept.
async fn refresh_with_retry(app: &AppHandle) -> Result<SessionView, String> {
    match tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || refresh_plan(&app)
    })
    .await
    .map_err(|cause| format!("The sign-in check could not run: {cause}"))?
    {
        Ok(view) => Ok(view),
        Err(first) => {
            if first != "SESSION_REJECTED" {
                return Err(first);
            }
            let state = app.state::<AuthState>();
            state.load();
            let refresh = state
                .session
                .lock()
                .ok()
                .and_then(|slot| slot.as_ref().map(|s| s.refresh_token.clone()));
            let Some(refresh) = refresh else {
                let view = state.clear();
                let _ = app.emit(EVENT_SESSION_CHANGED, view.clone());
                return Ok(view);
            };
            let granted = tauri::async_runtime::spawn_blocking(move || refresh_grant(&refresh))
                .await
                .map_err(|cause| format!("The session refresh could not run: {cause}"))?;
            match granted {
                Ok(granted) => {
                    state.load();
                    if let Some(stored) = state.session.lock().ok().and_then(|slot| slot.clone()) {
                        state.store_current(
                            &stored.access_token,
                            StoredSession {
                                access_token: granted.access_token,
                                refresh_token: granted.refresh_token,
                                email: granted.email.or(stored.email),
                                name: granted.name.or(stored.name),
                                plan: stored.plan,
                                interval: stored.interval,
                            },
                        )?;
                    }
                }
                // An unrefreshable session is a dead session: the honest end
                // is the sign-in form, not a paywall built on a stale token.
                Err(_) => {
                    let view = state.clear();
                    let _ = app.emit(EVENT_SESSION_CHANGED, view.clone());
                    return Ok(view);
                }
            }
            let result = tauri::async_runtime::spawn_blocking({
                let app = app.clone();
                move || refresh_plan(&app)
            })
            .await
            .map_err(|cause| format!("The sign-in check could not run: {cause}"))?;
            match result {
                Err(error) if error == "SESSION_REJECTED" => {
                    let view = state.clear();
                    let _ = app.emit(EVENT_SESSION_CHANGED, view.clone());
                    Ok(view)
                }
                other => other,
            }
        }
    }
}

/// Asks the site to start a Stripe checkout and returns the URL to open.
/// One refresh attempt, same as the plan check.
async fn checkout_url_with_retry(app: &AppHandle, cycle: &str) -> Result<String, String> {
    let attempt = |app: &AppHandle, cycle: &str| -> Result<String, String> {
        let state = app.state::<AuthState>();
        state.load();
        let access = state
            .session
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|s| s.access_token.clone()));
        let Some(access) = access else {
            return Err("Sign in first — checkout belongs to an account.".into());
        };
        let client = http_client()?;
        let response = client
            .post(format!("{}/api/stripe/checkout", site_url()))
            .bearer_auth(&access)
            // The web checkout uses Elements and returns a client secret. The
            // desktop has no browser session to mount that surface, so ask
            // the same authenticated endpoint for a hosted Checkout URL.
            .json(&serde_json::json!({ "period": cycle, "surface": "desktop" }))
            .send()
            .map_err(|cause| {
                format!("Could not reach {} to start checkout: {cause}", site_url())
            })?;
        let status = response.status();
        let body = response
            .text()
            .map_err(|cause| format!("Checkout returned an unreadable answer: {cause}"))?;
        if status.as_u16() == 401 || status.as_u16() == 403 {
            return Err("REJECTED".into());
        }
        if status.as_u16() == 503 {
            return Err("Checkout is temporarily unavailable. Please try again.".into());
        }
        if !status.is_success() {
            return Err(format!(
                "{} answered {} while starting checkout.",
                site_url(),
                status.as_u16()
            ));
        }
        #[derive(Deserialize)]
        struct CheckoutReply {
            url: Option<String>,
        }
        let reply: CheckoutReply = serde_json::from_str(&body)
            .map_err(|cause| format!("Checkout returned an unreadable answer: {cause}"))?;
        reply
            .url
            .ok_or_else(|| "Checkout did not return a page to open.".to_string())
    };

    match tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        let cycle = cycle.to_string();
        move || attempt(&app, &cycle)
    })
    .await
    .map_err(|cause| format!("Checkout could not run: {cause}"))?
    {
        Ok(url) => Ok(url),
        Err(first) if first == "REJECTED" => {
            // The token aged out mid-flow: refresh once, then ask again.
            refresh_with_retry(app).await?;
            tauri::async_runtime::spawn_blocking({
                let app = app.clone();
                let cycle = cycle.to_string();
                move || attempt(&app, &cycle)
            })
            .await
            .map_err(|cause| format!("Checkout could not run: {cause}"))?
        }
        Err(first) => Err(first),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_commands_fail_closed_and_account_and_stop_controls_remain_available() {
        for command in [
            "start_runtime_session",
            "agent_chat_turn",
            "start_proofcheck_scan",
            "write_project_file",
            "run_automation_now",
            "remote_access_enable",
            "future_premium_command",
        ] {
            assert!(!command_without_pro(command), "{command}");
        }
        for command in [
            "auth_sign_in",
            "auth_refresh",
            "auth_open_checkout",
            "auth_open_sign_in",
            "auth_open_sign_up",
            "auth_sign_out",
            "agent_chat_stop",
            "computer_use_stop_session",
            "cancel_proofcheck_scan",
        ] {
            assert!(command_without_pro(command), "{command}");
        }
    }

    #[test]
    fn a_slow_session_read_does_not_hold_the_loaded_flag() {
        use std::sync::{Arc, Mutex as StdMutex};

        let loaded = Arc::new(StdMutex::new(false));
        let gate = StdMutex::new(());
        let slot = StdMutex::new(None);
        let during_read = Arc::clone(&loaded);
        load_once(loaded.as_ref(), &gate, &slot, || {
            // If the flag were held across the read, try_lock would fail and
            // a blocking lock on the WebView's thread would never return.
            assert!(
                during_read.try_lock().is_ok(),
                "session load held the loaded flag across the Keychain read"
            );
            Some(7_u8)
        });
        assert_eq!(*slot.lock().unwrap(), Some(7));
        assert!(*loaded.lock().unwrap());
    }

    #[test]
    fn access_token_unexpired_reads_jwt_exp() {
        let far_future = unsigned_jwt(4_102_444_800);
        let already_expired = unsigned_jwt(1);
        assert!(access_token_unexpired(&far_future, 60));
        assert!(!access_token_unexpired(&already_expired, 60));
        assert!(!access_token_unexpired("not-a-jwt", 60));
    }

    fn unsigned_jwt(exp: u64) -> String {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(format!(r#"{{"exp":{exp}}}"#).as_bytes());
        format!("eyJhbGciOiJub25lIn0.{payload}.sig")
    }

    #[test]
    fn disk_plan_and_expired_or_other_account_leases_cannot_unlock_native_commands() {
        let state = AuthState::default();
        *state.loaded.lock().unwrap() = true;
        *state.session.lock().unwrap() = Some(StoredSession {
            access_token: "test-account".into(),
            refresh_token: "test-refresh".into(),
            email: None,
            name: None,
            plan: PLAN_PRO.into(),
            interval: None,
        });
        assert!(!state.has_verified_pro());
        *state.verified_pro.lock().unwrap() =
            Some(("other-account".into(), std::time::Instant::now()));
        assert!(!state.has_verified_pro());
        *state.verified_pro.lock().unwrap() = Some((
            "test-account".into(),
            std::time::Instant::now() - Duration::from_secs(61),
        ));
        assert!(!state.has_verified_pro());
        *state.verified_pro.lock().unwrap() =
            Some(("test-account".into(), std::time::Instant::now()));
        assert!(state.has_verified_pro());
        state.invalidate_pro();
        assert!(!state.has_verified_pro());
    }

    #[test]
    fn release_ignores_a_fake_entitlement_server() {
        assert_eq!(
            configured_endpoint(
                SITE_URL_DEFAULT,
                Some("http://127.0.0.1:9999".into()),
                false
            ),
            SITE_URL_DEFAULT
        );
        assert_eq!(
            configured_endpoint(SITE_URL_DEFAULT, Some("http://127.0.0.1:9999".into()), true),
            "http://127.0.0.1:9999"
        );
    }

    #[test]
    fn only_pro_unlocks() {
        assert_eq!(normalize_plan("pro"), PLAN_PRO);
        assert_eq!(normalize_plan("Pro"), PLAN_PRO);
        assert_eq!(normalize_plan(" PRO "), PLAN_PRO);
        assert_eq!(normalize_plan("professional"), PLAN_FREE);
        assert_eq!(normalize_plan("free"), PLAN_FREE);
        assert_eq!(normalize_plan(""), PLAN_FREE);
        assert_eq!(normalize_plan("lifetime-deal"), PLAN_FREE);
        assert_eq!(normalize_plan("process"), PLAN_FREE);
    }

    #[test]
    fn cycles_are_two() {
        assert_eq!(normalize_cycle("monthly"), "monthly");
        assert_eq!(normalize_cycle("Annual"), "annual");
        assert_eq!(normalize_cycle("weekly"), "monthly");
    }

    #[test]
    fn builds_use_the_public_site_for_plan_checks_by_default() {
        assert_eq!(SITE_URL_DEFAULT, "https://proofstack.org");
        assert!(!SITE_URL_DEFAULT.contains("localhost"));
    }

    #[test]
    fn browser_sign_in_url_keeps_callback_and_state_as_sibling_params() {
        let url = browser_auth_handoff_url(
            "https://proofstack.org",
            "sign-in",
            "http://127.0.0.1:4242/auth/callback",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        )
        .expect("url");
        let parsed = reqwest::Url::parse(&url).expect("parses");
        let pairs: std::collections::HashMap<String, String> = parsed
            .query_pairs()
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect();
        assert_eq!(
            pairs.get("next").map(String::as_str),
            Some("/desktop/complete")
        );
        assert_eq!(
            pairs.get("callback").map(String::as_str),
            Some("http://127.0.0.1:4242/auth/callback")
        );
        assert_eq!(
            pairs.get("state").map(String::as_str),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert!(!pairs
            .get("next")
            .is_some_and(|value| value.contains('?') || value.contains('&')));
    }

    #[test]
    fn documented_shape_parses() {
        let parsed = parse_session_response(
            r#"{"user":{"email":"a@b.c","name":"Monish"},"plan":"pro","interval":"annual"}"#,
        )
        .expect("parses");
        assert_eq!(parsed.email.as_deref(), Some("a@b.c"));
        assert_eq!(parsed.name.as_deref(), Some("Monish"));
        assert_eq!(parsed.plan, PLAN_PRO);
        assert_eq!(parsed.interval.as_deref(), Some("annual"));
    }

    #[test]
    fn flat_shape_parses_too() {
        let parsed = parse_session_response(r#"{"email":"a@b.c","plan":"free"}"#).expect("parses");
        assert_eq!(parsed.email.as_deref(), Some("a@b.c"));
        assert_eq!(parsed.name, None);
        assert_eq!(parsed.plan, PLAN_FREE);
        assert_eq!(parsed.interval, None);
    }

    #[test]
    fn a_missing_plan_is_free_never_pro() {
        let parsed = parse_session_response(r#"{"user":{"email":"a@b.c"}}"#).expect("parses");
        assert_eq!(parsed.plan, PLAN_FREE);
        assert_eq!(parsed.interval, None);
    }

    #[test]
    fn garbage_is_an_error_not_a_plan() {
        assert!(parse_session_response("not json").is_err());
        assert!(parse_session_response("[]").is_err());
        assert!(parse_session_response("").is_err());
    }

    #[test]
    fn empty_strings_are_no_identity() {
        let parsed = parse_session_response(r#"{"user":{"email":"  ","name":""},"plan":"pro"}"#)
            .expect("parses");
        assert_eq!(parsed.email, None);
        assert_eq!(parsed.name, None);
        assert_eq!(parsed.plan, PLAN_PRO);
        assert_eq!(parsed.interval, None);
    }

    #[test]
    fn gotrue_session_parses_identity_and_tokens() {
        let session: GoTrueSession = serde_json::from_str(
            r#"{"access_token":"a.t","refresh_token":"r","user":{"email":"a@b.c",
               "user_metadata":{"full_name":"Monish"}}}"#,
        )
        .expect("parses");
        let granted = granted_from(session);
        assert_eq!(granted.access_token, "a.t");
        assert_eq!(granted.refresh_token, "r");
        assert_eq!(granted.email.as_deref(), Some("a@b.c"));
        assert_eq!(granted.name.as_deref(), Some("Monish"));
    }

    #[test]
    fn gotrue_session_without_a_user_still_carries_tokens() {
        let session: GoTrueSession =
            serde_json::from_str(r#"{"access_token":"a.t","refresh_token":"r"}"#).expect("parses");
        let granted = granted_from(session);
        assert_eq!(granted.email, None);
        assert_eq!(granted.name, None);
    }

    #[test]
    fn the_two_gotrue_error_shapes_both_read() {
        assert_eq!(
            parse_gotrue_error(r#"{"code":400,"msg":"Invalid login credentials"}"#),
            "That email and password don't match an account."
        );
        assert_eq!(
            parse_gotrue_error(
                r#"{"error":"invalid_grant","error_description":"Email not confirmed"}"#
            ),
            "Confirm your email first — the code is in your inbox."
        );
    }

    #[test]
    fn an_unknown_error_passes_through_unchanged() {
        assert_eq!(
            parse_gotrue_error(r#"{"msg":"Password length should be exactly 8"}"#),
            "Password length should be exactly 8"
        );
        assert_eq!(parse_gotrue_error("gateway timeout"), "gateway timeout");
    }

    #[test]
    fn rate_limiting_gets_its_own_words() {
        assert_eq!(
            parse_gotrue_error(r#"{"msg":"Too many requests. Try again later"}"#),
            "Too many tries. Wait a minute and try again."
        );
    }

    #[test]
    fn signed_out_view_is_free_and_empty() {
        let view = SessionView::signed_out();
        assert!(!view.signed_in);
        assert_eq!(view.plan, PLAN_FREE);
    }
}
