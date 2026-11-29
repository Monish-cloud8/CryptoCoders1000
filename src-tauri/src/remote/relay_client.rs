//! Outbound FlagForge AI desktop connection to the Cloudflare relay.
//!
//! The relay client is deliberately the only network-aware part of the remote
//! module. It owns no agent logic: requests are decoded here, authorized with
//! the existing `RemoteApi`, and the result is serialized back to the relay.

use super::api::RemoteApi;
use super::device_registry::DeviceRegistry;
use super::errors::{RemoteError, RemoteResult};
use super::events::EventSubscription;
use super::identity::DesktopIdentity;
use super::live_voice::LiveVoiceManager;
use super::protocol::{self, Operation, PairingCredentialPayload, RequestEnvelope, WireEnvelope};
use super::relay_v2::{
    self, ClientTunnelPhase, DesktopTunnelEnvelope, InboundTunnelMessage, RelayTunnelV2,
    TunnelControl,
};
use super::router::{
    DispatchPermit, RemoteRequestContext, RemoteRouter, RemoteTransportKind, RequestAdmission,
};
use crate::credentials::{CredentialStore, MacOsKeychainCredentialStore};
use base64::Engine;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use rand::{Rng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{interval, timeout, Instant, MissedTickBehavior};
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::protocol::{Message, WebSocketConfig};
use uuid::Uuid;

pub const REMOTE_CONFIG_FILE: &str = "remote.json";
pub const REMOTE_DEVICE_CREDENTIAL_ID: &str = "remote.device-secret";
pub const DEFAULT_RELAY_URL_ENV: &str = "PROOFSTACK_RELAY_URL";
pub const REMOTE_ACCESS_ENV: &str = "PROOFSTACK_REMOTE_ACCESS_ENABLED";
pub const DEFAULT_DIRECT_PORT: u16 = super::direct_server::DEFAULT_DIRECT_PORT;

const EVENT_QUEUE_CAPACITY: usize = 256;
const OUTGOING_QUEUE_CAPACITY: usize = 128;
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const HEARTBEAT: Duration = Duration::from_secs(25);
const RELAY_LIVENESS_TIMEOUT: Duration = Duration::from_secs(60);
const STABLE_CONNECTION_INTERVAL: Duration = Duration::from_secs(30);
const AUTH_TIMEOUT: Duration = Duration::from_secs(10);
const PAIRING_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default = "default_direct_port")]
    pub direct_port: u16,
}

fn default_direct_port() -> u16 {
    DEFAULT_DIRECT_PORT
}

impl Default for RemoteAccessConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            relay_url: None,
            device_id: None,
            direct_port: DEFAULT_DIRECT_PORT,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessStatus {
    pub enabled: bool,
    pub configured: bool,
    pub device_id: Option<String>,
    pub relay_url: Option<String>,
    pub online: bool,
}

pub fn load_config(root: &Path) -> Result<RemoteAccessConfig, String> {
    let path = root.join(REMOTE_CONFIG_FILE);
    match fs::read_to_string(path) {
        Ok(contents) => serde_json::from_str(&contents)
            .map_err(|_| "Remote access configuration is unreadable.".to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(RemoteAccessConfig::default())
        }
        Err(_) => Err("Remote access configuration could not be read.".to_string()),
    }
}

pub fn enable(
    root: &Path,
    relay_url: Option<String>,
    direct_port: Option<u16>,
) -> Result<RemoteAccessConfig, String> {
    let mut config = load_config(root)?;
    let relay_url = relay_url
        .or(config.relay_url.clone())
        .or_else(|| std::env::var(DEFAULT_RELAY_URL_ENV).ok());
    if let Some(relay_url) = relay_url.as_deref() {
        validate_relay_url(relay_url)?;
    }
    let direct_port = direct_port.unwrap_or(config.direct_port);
    if direct_port == 0 {
        return Err("Direct remote access port must be between 1 and 65535.".to_string());
    }

    let device_id = config
        .device_id
        .unwrap_or_else(|| format!("desktop_{}", Uuid::new_v4()));
    validate_device_id(&device_id)?;
    config.enabled = true;
    config.relay_url = relay_url;
    config.device_id = Some(device_id);
    config.direct_port = direct_port;
    save_config(root, &config)?;
    Ok(config)
}

pub fn disable(root: &Path) -> Result<RemoteAccessConfig, String> {
    let mut config = load_config(root)?;
    config.enabled = false;
    save_config(root, &config)?;
    Ok(config)
}

pub fn status(root: &Path, online: bool) -> Result<RemoteAccessStatus, String> {
    let config = load_config(root)?;
    Ok(RemoteAccessStatus {
        enabled: config.enabled,
        configured: config.enabled && config.device_id.is_some(),
        device_id: config.device_id,
        relay_url: config.relay_url,
        online,
    })
}

fn save_config(root: &Path, config: &RemoteAccessConfig) -> Result<(), String> {
    fs::create_dir_all(root)
        .map_err(|_| "Remote access data folder is unavailable.".to_string())?;
    let path = root.join(REMOTE_CONFIG_FILE);
    let temporary = root.join(format!(".{REMOTE_CONFIG_FILE}.tmp"));
    let contents = serde_json::to_vec_pretty(config)
        .map_err(|_| "Remote access configuration could not be encoded.".to_string())?;
    let mut file = fs::File::create(&temporary)
        .map_err(|_| "Remote access configuration could not be written.".to_string())?;
    file.write_all(&contents)
        .and_then(|_| file.sync_all())
        .map_err(|_| "Remote access configuration could not be written.".to_string())?;
    fs::rename(temporary, path)
        .map_err(|_| "Remote access configuration could not be committed.".to_string())
}

fn validate_relay_url(url: &str) -> Result<(), String> {
    if url.len() > 2048 || url.chars().any(char::is_control) || !url.starts_with("wss://") {
        return Err("Remote relay URL must be a valid wss:// URL.".to_string());
    }
    let host = url
        .strip_prefix("wss://")
        .and_then(|value| value.split(['/', '?', '#']).next())
        .filter(|value| !value.is_empty() && !value.contains('@'));
    if host.is_none() {
        return Err("Remote relay URL must include a host.".to_string());
    }
    Ok(())
}

fn validate_device_id(device_id: &str) -> Result<(), String> {
    if device_id.len() > 128
        || !device_id.starts_with("desktop_")
        || device_id[8..].parse::<Uuid>().is_err()
    {
        Err("Remote device identity is invalid.".to_string())
    } else {
        Ok(())
    }
}

fn ensure_device_secret() -> Result<(), String> {
    let store = MacOsKeychainCredentialStore;
    if store
        .read_vault_only(REMOTE_DEVICE_CREDENTIAL_ID)
        .map_err(|_| "Secure device credential storage is unavailable.".to_string())?
        .is_some()
    {
        return Ok(());
    }
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    let secret = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    store
        .save(REMOTE_DEVICE_CREDENTIAL_ID, &secret)
        .map_err(|_| "Secure device credential storage is unavailable.".to_string())?;
    Ok(())
}

fn read_device_secret() -> Result<String, RemoteError> {
    MacOsKeychainCredentialStore
        .read_vault_only(REMOTE_DEVICE_CREDENTIAL_ID)
        .map_err(|_| RemoteError::AuthenticationFailed)?
        .filter(|secret| !secret.is_empty())
        .ok_or(RemoteError::AuthenticationFailed)
}

/// Everything a relay socket is authenticated with. `restart_remote_relay`
/// runs on every account poll — every few seconds for a free plan — and the
/// poll normally comes back with the same token. Tearing a healthy socket down
/// for a token that did not change dropped Desktop out of the DeviceRoom, so
/// the phone flipped between Online and Offline every poll cycle.
#[derive(PartialEq, Eq)]
struct RelayBinding {
    device_id: String,
    relay_url: String,
    access_token: Option<String>,
}

/// Whether an existing socket must be replaced to serve `next`.
fn relay_restart_needed(
    running: bool,
    current: Option<&RelayBinding>,
    next: &RelayBinding,
) -> bool {
    !running || current != Some(next)
}

#[derive(Default)]
pub struct RelayController {
    state: Mutex<RelayControllerState>,
    router: Arc<RemoteRouter>,
}

#[derive(Default)]
struct RelayControllerState {
    /// `Some` exactly while a relay task is live: `shutdown` takes it, and so
    /// does the replacement in `start`.
    handle: Option<RemoteRelayHandle>,
    binding: Option<RelayBinding>,
    secure_resources: Option<RelaySecureResources>,
}

#[derive(Clone)]
struct RelaySecureResources {
    identity: Arc<DesktopIdentity>,
    registry: Arc<DeviceRegistry>,
}

impl RelaySecureResources {
    fn same_as(&self, identity: &Arc<DesktopIdentity>, registry: &Arc<DeviceRegistry>) -> bool {
        Arc::ptr_eq(&self.identity, identity) && Arc::ptr_eq(&self.registry, registry)
    }
}

impl RelayController {
    pub(crate) fn router(&self) -> Arc<RemoteRouter> {
        self.router.clone()
    }

    /// Binds Relay Tunnel V2 to the exact same identity and device registry
    /// used by Direct. The supervisor should call this after creating its
    /// DirectResources and before starting/restarting the relay.
    pub(crate) fn bind_secure_resources(
        &self,
        identity: Arc<DesktopIdentity>,
        registry: Arc<DeviceRegistry>,
    ) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Remote relay state is unavailable.".to_string())?;
        let changed = state
            .secure_resources
            .as_ref()
            .is_none_or(|current| !current.same_as(&identity, &registry));
        state.secure_resources = Some(RelaySecureResources { identity, registry });
        if changed {
            // Force the next normal start/restart call to replace a legacy-only
            // handle with one bound to these exact shared secure resources.
            state.binding = None;
        }
        Ok(())
    }

    /// Drops any live Tunnel V2 session mapped to `secure_device_id` and asks
    /// the relay to revoke each corresponding outer client credential. The
    /// caller remains responsible for revoking the shared DeviceRegistry entry
    /// and terminating Direct sessions through the supervisor.
    pub(crate) async fn revoke_mapped_outer_clients(
        &self,
        secure_device_id: &str,
    ) -> Result<usize, String> {
        let handle = self
            .state
            .lock()
            .ok()
            .and_then(|state| state.handle.as_ref().cloned())
            .ok_or_else(|| "Remote relay is offline.".to_string())?;
        handle.revoke_mapped_outer_clients(secure_device_id).await
    }

    pub fn start(
        &self,
        root: PathBuf,
        api: Arc<RemoteApi>,
        supabase_access_token: Option<String>,
        app: tauri::AppHandle,
    ) -> Result<(), String> {
        let config = load_config(&root)?;
        if !config.enabled {
            return Ok(());
        }
        let device_id = config
            .device_id
            .clone()
            .ok_or_else(|| "Remote device identity is not configured.".to_string())?;
        let relay_url = config
            .relay_url
            .clone()
            .ok_or_else(|| "Remote relay URL is not configured.".to_string())?;
        let binding = RelayBinding {
            device_id: device_id.clone(),
            relay_url: relay_url.clone(),
            access_token: supabase_access_token.clone(),
        };
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Remote relay state is unavailable.".to_string())?;
        if !relay_restart_needed(state.handle.is_some(), state.binding.as_ref(), &binding) {
            // A live socket already speaks for this device with this token. The
            // task reads the in-memory token again on every reconnect, so an
            // unchanged binding needs nothing from here.
            return Ok(());
        }
        ensure_device_secret().map_err(|_| {
            "Secure device credential storage is unavailable; remote relay stayed offline."
                .to_string()
        })?;
        let secret = read_device_secret().map_err(|_| {
            "Secure device credential storage is unavailable; remote access stayed offline."
                .to_string()
        })?;
        let voice = Arc::new(LiveVoiceManager::new(api.event_hub()));
        let tunnel = state.secure_resources.as_ref().map(|resources| {
            Arc::new(RelayTunnelV2::new(
                resources.identity.clone(),
                resources.registry.clone(),
            ))
        });
        let handle = RemoteRelayHandle::spawn(
            device_id,
            relay_url,
            secret,
            supabase_access_token,
            api,
            app,
            voice,
            self.router.clone(),
            tunnel,
        );
        if let Some(previous) = state.handle.replace(handle) {
            previous.shutdown();
        }
        state.binding = Some(binding);
        Ok(())
    }

    pub fn shutdown(&self) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(handle) = state.handle.take() {
                handle.shutdown();
            }
        }
    }

    pub fn online(&self) -> bool {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.handle.as_ref().map(RemoteRelayHandle::online))
            .unwrap_or(false)
    }

    pub async fn create_pairing(&self) -> Result<PairingCredentialPayload, String> {
        let handle = self
            .state
            .lock()
            .ok()
            .and_then(|state| state.handle.as_ref().cloned())
            .ok_or_else(|| "Remote access is disabled or offline.".to_string())?;
        handle
            .create_pairing()
            .await
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone)]
struct RemoteRelayHandle {
    shutdown: watch::Sender<bool>,
    pairing: mpsc::Sender<PairingCommand>,
    tunnel_control: mpsc::Sender<TunnelControl>,
    online: Arc<AtomicBool>,
    voice: Arc<LiveVoiceManager>,
    tunnel: Option<Arc<RelayTunnelV2>>,
}

impl RemoteRelayHandle {
    fn spawn(
        device_id: String,
        relay_url: String,
        secret: String,
        supabase_access_token: Option<String>,
        api: Arc<RemoteApi>,
        app: tauri::AppHandle,
        voice: Arc<LiveVoiceManager>,
        router: Arc<RemoteRouter>,
        tunnel: Option<Arc<RelayTunnelV2>>,
    ) -> Self {
        let (shutdown, shutdown_rx) = watch::channel(false);
        let (pairing, pairing_rx) = mpsc::channel(8);
        let (tunnel_control, tunnel_control_rx) = mpsc::channel(16);
        let online = Arc::new(AtomicBool::new(false));
        let online_for_task = online.clone();
        tauri::async_runtime::spawn(run_client(
            device_id,
            relay_url,
            secret,
            supabase_access_token,
            api,
            app,
            voice.clone(),
            router,
            tunnel.clone(),
            pairing_rx,
            tunnel_control_rx,
            shutdown_rx,
            online_for_task,
        ));
        Self {
            shutdown,
            pairing,
            tunnel_control,
            online,
            voice,
            tunnel,
        }
    }

    fn shutdown(&self) {
        self.voice.shutdown();
        let _ = self.shutdown.send(true);
    }

    fn online(&self) -> bool {
        self.online.load(Ordering::Acquire)
    }

    async fn create_pairing(&self) -> RemoteResult<PairingCredentialPayload> {
        let (reply, receiver) = oneshot::channel();
        self.pairing
            .send(PairingCommand { reply })
            .await
            .map_err(|_| RemoteError::DeviceOffline)?;
        timeout(PAIRING_TIMEOUT, receiver)
            .await
            .map_err(|_| RemoteError::DeviceOffline)?
            .map_err(|_| RemoteError::DeviceOffline)?
    }

    async fn revoke_mapped_outer_clients(&self, secure_device_id: &str) -> Result<usize, String> {
        let Some(tunnel) = self.tunnel.as_ref() else {
            return Ok(0);
        };
        let clients = tunnel.terminate_secure_device(secure_device_id);
        for client_id in &clients {
            self.tunnel_control
                .send(TunnelControl::revoke_client(client_id.clone()))
                .await
                .map_err(|_| "Remote relay control channel is unavailable.".to_string())?;
        }
        Ok(clients.len())
    }
}

struct PairingCommand {
    reply: oneshot::Sender<RemoteResult<PairingCredentialPayload>>,
}

fn forward_events(
    subscription: EventSubscription,
    sender: mpsc::Sender<super::events::EventEnvelope>,
    stop: Arc<AtomicBool>,
) {
    while !stop.load(Ordering::Acquire) {
        match subscription.recv_timeout(Duration::from_millis(500)) {
            Ok(event) => {
                if sender.blocking_send(event).is_err() {
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_client(
    device_id: String,
    relay_url: String,
    secret: String,
    supabase_access_token: Option<String>,
    api: Arc<RemoteApi>,
    app: tauri::AppHandle,
    voice: Arc<LiveVoiceManager>,
    router: Arc<RemoteRouter>,
    tunnel: Option<Arc<RelayTunnelV2>>,
    mut pairing_rx: mpsc::Receiver<PairingCommand>,
    mut tunnel_control_rx: mpsc::Receiver<TunnelControl>,
    mut shutdown_rx: watch::Receiver<bool>,
    online: Arc<AtomicBool>,
) {
    let mut backoff = INITIAL_BACKOFF;

    loop {
        if relay_stopped(&shutdown_rx) {
            break;
        }
        let endpoint = format!("{}/ws/{}", relay_url.trim_end_matches('/'), device_id);
        let mut websocket_config = WebSocketConfig::default();
        // V1 application frames still decode through protocol::decode() and
        // retain their exact 256 KiB cap. The WebSocket itself must admit the
        // larger encoded V2 wrapper after AEAD + base64 expansion.
        websocket_config.max_message_size = Some(relay_v2::MAX_TUNNEL_MESSAGE_BYTES);
        websocket_config.max_frame_size = Some(relay_v2::MAX_TUNNEL_MESSAGE_BYTES);
        let connected = connect_async_with_config(endpoint, Some(websocket_config), false).await;
        let Ok((mut socket, _response)) = connected else {
            wait_before_reconnect(&mut shutdown_rx, backoff).await;
            backoff = next_backoff(backoff);
            continue;
        };

        // Handshake uses a live JWT. Capturing the token at process start
        // left Desktop offline after a Worker deploy once that JWT expired.
        let token = crate::auth::AuthState::relay_access_token(&app)
            .await
            .or_else(|| supabase_access_token.clone());
        let authenticated = authenticate(&mut socket, &device_id, &secret, token.as_deref()).await;
        if !authenticated {
            let _ = socket.close(None).await;
            wait_before_reconnect(&mut shutdown_rx, backoff).await;
            backoff = next_backoff(backoff);
            continue;
        }
        if let Some(tunnel) = tunnel.as_ref() {
            // Secure counters and epochs are scoped to one physical Desktop ↔
            // relay socket. Never carry an authenticated channel across a relay
            // reconnect; the phone must establish a fresh hello/epoch.
            tunnel.reset_sessions();
        }
        online.store(true, Ordering::Release);
        write_development_pairing(&mut socket).await;
        // Each connection owns a fresh subscription. A slow/offline relay can
        // overflow the bounded event hub, which disconnects that subscriber.
        // Reusing its closed receiver would spin forever and lose future events.
        let (event_tx, mut event_rx) = mpsc::channel(EVENT_QUEUE_CAPACITY);
        let bridge_stop = Arc::new(AtomicBool::new(false));
        let subscription = api.event_hub().subscribe();
        let bridge_stop_for_task = bridge_stop.clone();
        tauri::async_runtime::spawn_blocking(move || {
            forward_events(subscription, event_tx, bridge_stop_for_task)
        });
        let mut stable_connection = false;
        let _ = connection_loop(
            &mut socket,
            &app,
            &api,
            &voice,
            &mut pairing_rx,
            &mut tunnel_control_rx,
            &mut event_rx,
            &mut shutdown_rx,
            &router,
            tunnel.as_ref(),
            &mut stable_connection,
        )
        .await;
        if let Some(tunnel) = tunnel.as_ref() {
            tunnel.reset_sessions();
        }
        bridge_stop.store(true, Ordering::Release);
        drop(event_rx); // Unblock a bridge waiting to forward into a full queue.
        online.store(false, Ordering::Release);
        fail_waiting_pairings(&mut pairing_rx);
        let _ = socket.close(None).await;
        if relay_stopped(&shutdown_rx) {
            break;
        }
        if stable_connection {
            backoff = INITIAL_BACKOFF;
        }
        wait_before_reconnect(&mut shutdown_rx, backoff).await;
        backoff = next_backoff(backoff);
    }
    online.store(false, Ordering::Release);
}

fn relay_stopped(shutdown: &watch::Receiver<bool>) -> bool {
    *shutdown.borrow() || shutdown.has_changed().is_err()
}

async fn write_development_pairing<S>(socket: &mut S)
where
    S: Sink<Message>
        + Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let Ok(path) = std::env::var("PROOFSTACK_REMOTE_PAIRING_FILE") else {
        return;
    };
    if path.is_empty() {
        return;
    }
    let Ok(request) = RequestEnvelope::new(Operation::DesktopPairingCreate, json!({})) else {
        return;
    };
    let request_id = request.id.clone();
    if send_wire(socket, WireEnvelope::Request(request))
        .await
        .is_err()
    {
        return;
    }
    let Ok(Some(Ok(Message::Text(text)))) = timeout(PAIRING_TIMEOUT, socket.next()).await else {
        return;
    };
    let Ok(WireEnvelope::Response(response)) = protocol::decode(text.as_bytes()) else {
        return;
    };
    if response.id != request_id || response.operation != Operation::DesktopPairingCreate {
        return;
    }
    let Ok(payload) = serde_json::from_value::<PairingCredentialPayload>(response.payload) else {
        return;
    };
    let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(path)
    else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    let _ = file.write_all(payload.credential.as_bytes());
}

async fn authenticate<S>(
    socket: &mut S,
    device_id: &str,
    secret: &str,
    supabase_access_token: Option<&str>,
) -> bool
where
    S: Sink<Message>
        + Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let Some(supabase_access_token) = supabase_access_token.filter(|token| !token.is_empty())
    else {
        return false;
    };
    let Ok(request) = RequestEnvelope::new(
        Operation::DesktopAuthenticate,
        json!({
            "deviceId": device_id,
            "deviceSecret": secret,
            "supabaseAccessToken": supabase_access_token,
        }),
    ) else {
        return false;
    };
    let request_id = request.id.clone();
    if send_wire(socket, WireEnvelope::Request(request))
        .await
        .is_err()
    {
        return false;
    }
    let incoming = timeout(AUTH_TIMEOUT, socket.next()).await;
    let Ok(Some(Ok(Message::Text(text)))) = incoming else {
        return false;
    };
    let Ok(WireEnvelope::Response(response)) = protocol::decode(text.as_bytes()) else {
        return false;
    };
    authentication_response_matches(&response, &request_id)
}

fn authentication_response_matches(
    response: &protocol::ResponseEnvelope,
    request_id: &str,
) -> bool {
    response.id == request_id && response.operation == Operation::DesktopAuthenticate
}

async fn connection_loop<S>(
    socket: &mut S,
    app: &tauri::AppHandle,
    api: &Arc<RemoteApi>,
    voice: &Arc<LiveVoiceManager>,
    pairing_rx: &mut mpsc::Receiver<PairingCommand>,
    tunnel_control_rx: &mut mpsc::Receiver<TunnelControl>,
    event_rx: &mut mpsc::Receiver<super::events::EventEnvelope>,
    shutdown_rx: &mut watch::Receiver<bool>,
    router: &Arc<RemoteRouter>,
    tunnel: Option<&Arc<RelayTunnelV2>>,
    stable_connection: &mut bool,
) -> Result<(), RemoteError>
where
    S: Sink<Message>
        + Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>>
        + Unpin,
{
    let (outgoing_tx, mut outgoing_rx) = mpsc::channel(OUTGOING_QUEUE_CAPACITY);
    let overflow = Arc::new(AtomicBool::new(false));
    let mut controls: HashMap<String, oneshot::Sender<RemoteResult<PairingCredentialPayload>>> =
        HashMap::new();
    let mut heartbeat = interval(HEARTBEAT);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut health_check = interval(Duration::from_millis(250));
    health_check.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let connected_at = Instant::now();
    let mut last_liveness_proof = connected_at;
    let mut saw_liveness_proof = false;

    loop {
        match next_relay_input(
            socket,
            pairing_rx,
            tunnel_control_rx,
            event_rx,
            shutdown_rx,
            &mut outgoing_rx,
            &mut heartbeat,
            &mut health_check,
        )
        .await?
        {
            RelayInput::Shutdown => return Ok(()),
            RelayInput::Pairing(command) => {
                let request = RequestEnvelope::new(Operation::DesktopPairingCreate, json!({}))
                    .map_err(|_| RemoteError::Internal)?;
                controls.insert(request.id.clone(), command.reply);
                send_wire(socket, WireEnvelope::Request(request))
                    .await
                    .map_err(|_| RemoteError::DeviceOffline)?;
            }
            RelayInput::TunnelControl(control) => {
                send_outgoing(socket, OutgoingRelayMessage::TunnelControl(control))
                    .await
                    .map_err(|_| RemoteError::DeviceOffline)?;
            }
            RelayInput::Event(event) => {
                // Never trip overflow on events. Codex pane start bursts
                // RuntimeOutput + status changes; marking overflow used to
                // disconnect Desktop mid-start so the phone saw
                // Connecting↔Online and "connection lost".
                let wire = WireEnvelope::Event(event.into());
                let _ = outgoing_tx.try_send(OutgoingRelayMessage::V1(wire.clone()));
                if let Some(tunnel) = tunnel {
                    for encrypted in tunnel.seal_event(&wire) {
                        let _ = outgoing_tx.try_send(OutgoingRelayMessage::V2(encrypted));
                    }
                }
            }
            RelayInput::Outgoing(message) => {
                send_outgoing(socket, message)
                    .await
                    .map_err(|_| RemoteError::DeviceOffline)?;
            }
            RelayInput::Incoming(message) => {
                if relay_message_proves_liveness(&message) {
                    last_liveness_proof = Instant::now();
                    saw_liveness_proof = true;
                }
                let envelope = match message {
                    Message::Text(text) => Some(decode_relay_message(text.as_bytes())?),
                    Message::Binary(bytes) => Some(decode_relay_message(&bytes)?),
                    Message::Ping(payload) => {
                        socket
                            .send(Message::Pong(payload))
                            .await
                            .map_err(|_| RemoteError::DeviceOffline)?;
                        None
                    }
                    Message::Pong(_) | Message::Frame(_) => None,
                    Message::Close(_) => return Err(RemoteError::DeviceOffline),
                };
                if let Some(envelope) = envelope {
                    match envelope {
                        InboundRelayMessage::V1(envelope) => handle_incoming_v1(
                            envelope,
                            app,
                            api,
                            voice,
                            &outgoing_tx,
                            &overflow,
                            router,
                            &mut controls,
                        ),
                        InboundRelayMessage::V2(message) => {
                            if let Some(tunnel) = tunnel {
                                handle_incoming_v2(
                                    message,
                                    app,
                                    api,
                                    voice,
                                    &outgoing_tx,
                                    &overflow,
                                    router,
                                    tunnel.clone(),
                                );
                            }
                        }
                    }
                }
            }
            RelayInput::Heartbeat => {
                socket
                    .send(Message::Ping(Vec::new().into()))
                    .await
                    .map_err(|_| RemoteError::DeviceOffline)?;
            }
            RelayInput::HealthCheck => {
                if overflow.load(Ordering::Acquire) {
                    return Err(RemoteError::RateLimited);
                }
                let now = Instant::now();
                if relay_liveness_expired(now.saturating_duration_since(last_liveness_proof)) {
                    return Err(RemoteError::DeviceOffline);
                }
                if relay_connection_is_stable(
                    now.saturating_duration_since(connected_at),
                    saw_liveness_proof,
                ) {
                    *stable_connection = true;
                }
            }
        }
    }
}

fn relay_message_proves_liveness(message: &Message) -> bool {
    matches!(
        message,
        Message::Text(_) | Message::Binary(_) | Message::Pong(_)
    )
}

fn relay_liveness_expired(since_last_inbound: Duration) -> bool {
    since_last_inbound >= RELAY_LIVENESS_TIMEOUT
}

fn relay_connection_is_stable(authenticated_for: Duration, saw_inbound: bool) -> bool {
    saw_inbound && authenticated_for >= STABLE_CONNECTION_INTERVAL
}

enum RelayInput {
    Shutdown,
    Pairing(PairingCommand),
    TunnelControl(TunnelControl),
    Event(super::events::EventEnvelope),
    Outgoing(OutgoingRelayMessage),
    Incoming(Message),
    Heartbeat,
    HealthCheck,
}

// Keep the wait separate from dispatch so closed-channel and idle behavior can
// be exercised without a window, credentials, or a real relay connection.
async fn next_relay_input<S>(
    socket: &mut S,
    pairing: &mut mpsc::Receiver<PairingCommand>,
    tunnel_control: &mut mpsc::Receiver<TunnelControl>,
    events: &mut mpsc::Receiver<super::events::EventEnvelope>,
    shutdown: &mut watch::Receiver<bool>,
    outgoing: &mut mpsc::Receiver<OutgoingRelayMessage>,
    heartbeat: &mut tokio::time::Interval,
    health_check: &mut tokio::time::Interval,
) -> RemoteResult<RelayInput>
where
    S: Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    if relay_stopped(shutdown) {
        return Ok(RelayInput::Shutdown);
    }
    tokio::select! {
        changed = shutdown.changed() => {
            // A dropped owner is shutdown too; changed() otherwise stays ready.
            let _ = changed;
            Ok(RelayInput::Shutdown)
        }
        command = pairing.recv() => command.map(RelayInput::Pairing).ok_or(RemoteError::DeviceOffline),
        control = tunnel_control.recv() => control.map(RelayInput::TunnelControl).ok_or(RemoteError::DeviceOffline),
        // None is permanently ready. Exit instead of polling it (and the
        // WebSocket read buffer) continuously after event-hub overflow.
        event = events.recv() => event.map(RelayInput::Event).ok_or(RemoteError::RateLimited),
        message = outgoing.recv() => message.map(RelayInput::Outgoing).ok_or(RemoteError::DeviceOffline),
        incoming = socket.next() => match incoming {
            Some(Ok(message)) => Ok(RelayInput::Incoming(message)),
            _ => Err(RemoteError::DeviceOffline),
        },
        _ = heartbeat.tick() => Ok(RelayInput::Heartbeat),
        _ = health_check.tick() => Ok(RelayInput::HealthCheck),
    }
}

#[allow(clippy::too_many_arguments)]
enum InboundRelayMessage {
    V1(WireEnvelope),
    V2(InboundTunnelMessage),
}

#[derive(Clone)]
enum OutgoingRelayMessage {
    V1(WireEnvelope),
    V2(DesktopTunnelEnvelope),
    TunnelControl(TunnelControl),
}

fn decode_relay_message(bytes: &[u8]) -> RemoteResult<InboundRelayMessage> {
    match relay_v2::decode_if_v2(bytes) {
        Ok(Some(message)) => Ok(InboundRelayMessage::V2(message)),
        Ok(None) => protocol::decode(bytes).map(InboundRelayMessage::V1),
        Err(relay_v2::TunnelDecodeError::MessageTooLarge) => Err(RemoteError::MessageTooLarge),
        Err(relay_v2::TunnelDecodeError::InvalidTunnel) => Err(RemoteError::InvalidRequest),
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_incoming_v1(
    envelope: WireEnvelope,
    app: &tauri::AppHandle,
    api: &Arc<RemoteApi>,
    voice: &Arc<LiveVoiceManager>,
    outgoing: &mpsc::Sender<OutgoingRelayMessage>,
    overflow: &Arc<AtomicBool>,
    router: &Arc<RemoteRouter>,
    controls: &mut HashMap<String, oneshot::Sender<RemoteResult<PairingCredentialPayload>>>,
) {
    match envelope {
        WireEnvelope::Request(request) => match router.admit(&request) {
            RequestAdmission::Dispatch(permit)
                if request.operation == Operation::VoiceSessionAudio =>
            {
                spawn_streaming_dispatch(
                    request,
                    app.clone(),
                    api.clone(),
                    voice.clone(),
                    router.clone(),
                    permit,
                );
            }
            RequestAdmission::Dispatch(permit) => {
                spawn_dispatch(
                    request,
                    app.clone(),
                    api.clone(),
                    voice.clone(),
                    router.clone(),
                    permit,
                    outgoing.clone(),
                    overflow.clone(),
                );
            }
            RequestAdmission::Immediate(response) => {
                queue(outgoing, OutgoingRelayMessage::V1(response), overflow)
            }
            RequestAdmission::Drop => {}
        },
        WireEnvelope::Response(response) => {
            if let Some(reply) = controls.remove(&response.id) {
                let value = serde_json::from_value::<PairingCredentialPayload>(response.payload)
                    .map_err(|_| RemoteError::MalformedPayload);
                let _ = reply.send(value);
            }
        }
        WireEnvelope::Error(error) => {
            if let Some(reply) = controls.remove(&error.id) {
                let _ = reply.send(Err(error.error));
            }
        }
        WireEnvelope::Event(_) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_incoming_v2(
    message: InboundTunnelMessage,
    app: &tauri::AppHandle,
    api: &Arc<RemoteApi>,
    voice: &Arc<LiveVoiceManager>,
    outgoing: &mpsc::Sender<OutgoingRelayMessage>,
    overflow: &Arc<AtomicBool>,
    router: &Arc<RemoteRouter>,
    tunnel: Arc<RelayTunnelV2>,
) {
    let InboundTunnelMessage::Tunnel(envelope) = message else {
        // Tunnel errors/control acknowledgements are relay-owned transport
        // signals. They contain no product RPC data and need no application
        // dispatch on Desktop.
        return;
    };
    match envelope.phase {
        ClientTunnelPhase::ClientHello => {
            if let Ok(Some(response)) = tunnel.handle_client_hello(&envelope) {
                queue(outgoing, OutgoingRelayMessage::V2(response), overflow);
            }
        }
        ClientTunnelPhase::ClientAuth => {
            if let Ok(Some(response)) = tunnel.handle_client_auth(&envelope) {
                queue(outgoing, OutgoingRelayMessage::V2(response), overflow);
            }
        }
        ClientTunnelPhase::Request | ClientTunnelPhase::Stream => {
            let Ok(Some(decrypted)) = tunnel.open_request(&envelope) else {
                // Invalid, revoked, unauthenticated and stale-epoch secure
                // frames are deliberately dropped. Sending an app-layer error
                // outside encryption would disclose RPC state to the relay.
                return;
            };
            let context = RemoteRequestContext {
                transport: RemoteTransportKind::Relay,
                peer_id: Some(decrypted.route.secure_device_id().to_string()),
            };
            match router.admit(&decrypted.request) {
                RequestAdmission::Dispatch(permit) if decrypted.streaming => {
                    spawn_v2_streaming_dispatch(
                        decrypted.request,
                        context,
                        app.clone(),
                        api.clone(),
                        voice.clone(),
                        router.clone(),
                        permit,
                    );
                }
                RequestAdmission::Dispatch(permit) => {
                    spawn_v2_dispatch(
                        decrypted.request,
                        decrypted.route,
                        context,
                        app.clone(),
                        api.clone(),
                        voice.clone(),
                        router.clone(),
                        permit,
                        tunnel,
                        outgoing.clone(),
                        overflow.clone(),
                    );
                }
                RequestAdmission::Immediate(response) => {
                    if let Ok(Some(encrypted)) = tunnel.seal_response(&decrypted.route, &response) {
                        queue(outgoing, OutgoingRelayMessage::V2(encrypted), overflow);
                    }
                }
                RequestAdmission::Drop => {}
            }
        }
    }
}

fn spawn_v2_streaming_dispatch(
    request: RequestEnvelope,
    context: RemoteRequestContext,
    app: tauri::AppHandle,
    api: Arc<RemoteApi>,
    voice: Arc<LiveVoiceManager>,
    router: Arc<RemoteRouter>,
    permit: DispatchPermit,
) {
    tauri::async_runtime::spawn(async move {
        let _ = router
            .dispatch(&app, &api, &voice, &context, &request)
            .await;
        router.finish(permit, None);
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_v2_dispatch(
    request: RequestEnvelope,
    route: relay_v2::TunnelRoute,
    context: RemoteRequestContext,
    app: tauri::AppHandle,
    api: Arc<RemoteApi>,
    voice: Arc<LiveVoiceManager>,
    router: Arc<RemoteRouter>,
    permit: DispatchPermit,
    tunnel: Arc<RelayTunnelV2>,
    outgoing: mpsc::Sender<OutgoingRelayMessage>,
    overflow: Arc<AtomicBool>,
) {
    tauri::async_runtime::spawn(async move {
        let response = router
            .dispatch(&app, &api, &voice, &context, &request)
            .await;
        router.finish(permit, Some(&response));
        let Ok(Some(encrypted)) = tunnel.seal_response(&route, &response) else {
            return;
        };
        if outgoing
            .send(OutgoingRelayMessage::V2(encrypted))
            .await
            .is_err()
        {
            overflow.store(true, Ordering::Release);
        }
    });
}

fn spawn_streaming_dispatch(
    request: RequestEnvelope,
    app: tauri::AppHandle,
    api: Arc<RemoteApi>,
    voice: Arc<LiveVoiceManager>,
    router: Arc<RemoteRouter>,
    permit: DispatchPermit,
) {
    tauri::async_runtime::spawn(async move {
        // Audio is best-effort. Validation and provider enqueueing still run,
        // but there is deliberately no response envelope to put on the relay.
        let context = RemoteRequestContext::relay();
        let _ = router
            .dispatch(&app, &api, &voice, &context, &request)
            .await;
        router.finish(permit, None);
    });
}

fn spawn_dispatch(
    request: RequestEnvelope,
    app: tauri::AppHandle,
    api: Arc<RemoteApi>,
    voice: Arc<LiveVoiceManager>,
    router: Arc<RemoteRouter>,
    permit: DispatchPermit,
    outgoing: mpsc::Sender<OutgoingRelayMessage>,
    overflow: Arc<AtomicBool>,
) {
    tauri::async_runtime::spawn(async move {
        let context = RemoteRequestContext::relay();
        let response = router
            .dispatch(&app, &api, &voice, &context, &request)
            .await;
        router.finish(permit, Some(&response));
        // Await capacity so a PTY output burst cannot drop the response that
        // tells the phone the pane started. try_send + overflow used to kill
        // the relay socket while Codex was still booting.
        if outgoing
            .send(OutgoingRelayMessage::V1(response))
            .await
            .is_err()
        {
            overflow.store(true, Ordering::Release);
        }
    });
}

fn queue(
    sender: &mpsc::Sender<OutgoingRelayMessage>,
    message: OutgoingRelayMessage,
    overflow: &AtomicBool,
) {
    // Cached/duplicate mutation replies still use try_send on the hot path.
    // Prefer dropping nothing critical: only trip overflow when the channel is
    // closed or a non-event envelope cannot be queued.
    match sender.try_send(message) {
        Ok(()) => {}
        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
            overflow.store(true, Ordering::Release);
        }
        Err(tokio::sync::mpsc::error::TrySendError::Full(message)) => {
            if matches!(message, OutgoingRelayMessage::V1(WireEnvelope::Event(_))) {
                return;
            }
            overflow.store(true, Ordering::Release);
        }
    }
}

async fn send_outgoing<S>(socket: &mut S, message: OutgoingRelayMessage) -> Result<(), ()>
where
    S: Sink<Message> + Unpin,
{
    let text = match message {
        OutgoingRelayMessage::V1(envelope) => serde_json::to_string(&envelope).map_err(|_| ())?,
        OutgoingRelayMessage::V2(envelope) => {
            relay_v2::encode_desktop_tunnel(&envelope).map_err(|_| ())?
        }
        OutgoingRelayMessage::TunnelControl(control) => {
            relay_v2::encode_tunnel_control(&control).map_err(|_| ())?
        }
    };
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

async fn send_wire<S>(socket: &mut S, envelope: WireEnvelope) -> Result<(), ()>
where
    S: Sink<Message> + Unpin,
{
    let text = serde_json::to_string(&envelope).map_err(|_| ())?;
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}

async fn wait_before_reconnect(shutdown: &mut watch::Receiver<bool>, delay: Duration) {
    tokio::select! {
        _ = tokio::time::sleep(delay) => {}
        changed = shutdown.changed() => {
            let _ = changed;
        }
    }
}

fn next_backoff(current: Duration) -> Duration {
    let upper = current
        .as_millis()
        .saturating_mul(2)
        .min(MAX_BACKOFF.as_millis());
    let jitter = rand::rng().random_range(0..=upper.max(1) / 4);
    Duration::from_millis((upper.saturating_sub(upper / 4) + jitter) as u64)
}

fn fail_waiting_pairings(pairing_rx: &mut mpsc::Receiver<PairingCommand>) {
    while let Ok(command) = pairing_rx.try_recv() {
        let _ = command.reply.send(Err(RemoteError::DeviceOffline));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn desktop_authentication_requires_matching_request_id_and_operation() {
        let request = RequestEnvelope::new(Operation::DesktopAuthenticate, json!({})).unwrap();
        let response = protocol::response(&request, json!({ "ok": true })).unwrap();
        let WireEnvelope::Response(response) = response else {
            panic!("expected response");
        };
        assert!(authentication_response_matches(&response, &request.id));

        let mut wrong_id = response.clone();
        wrong_id.id = Uuid::new_v4().to_string();
        assert!(!authentication_response_matches(&wrong_id, &request.id));

        let other_request =
            RequestEnvelope::new(Operation::DesktopPairingCreate, json!({})).unwrap();
        let other = protocol::response(&other_request, json!({})).unwrap();
        let WireEnvelope::Response(other) = other else {
            panic!("expected response");
        };
        assert!(!authentication_response_matches(&other, &request.id));
    }

    #[tokio::test]
    async fn relay_wait_sleeps_when_idle_and_exits_when_event_bridge_closes() {
        let polls = AtomicUsize::new(0);
        let mut socket = futures_util::stream::poll_fn(|_| {
            polls.fetch_add(1, Ordering::Relaxed);
            std::task::Poll::Pending
        });
        let (_pairing_tx, mut pairing) = mpsc::channel(1);
        let (_control_tx, mut tunnel_control) = mpsc::channel(1);
        let (event_tx, mut events) = mpsc::channel(1);
        let (_shutdown_tx, mut shutdown) = watch::channel(false);
        let (_outgoing_tx, mut outgoing) = mpsc::channel(1);
        let later = tokio::time::Instant::now() + Duration::from_secs(60);
        let mut heartbeat = tokio::time::interval_at(later, HEARTBEAT);
        let mut health = tokio::time::interval_at(later, HEARTBEAT);

        let idle = timeout(
            Duration::from_millis(100),
            next_relay_input(
                &mut socket,
                &mut pairing,
                &mut tunnel_control,
                &mut events,
                &mut shutdown,
                &mut outgoing,
                &mut heartbeat,
                &mut health,
            ),
        )
        .await;
        assert!(idle.is_err(), "an idle relay should remain asleep");
        assert!(
            polls.load(Ordering::Relaxed) <= 3,
            "idle socket was repeatedly polled"
        );

        drop(event_tx);
        let closed = timeout(
            Duration::from_millis(100),
            next_relay_input(
                &mut socket,
                &mut pairing,
                &mut tunnel_control,
                &mut events,
                &mut shutdown,
                &mut outgoing,
                &mut heartbeat,
                &mut health,
            ),
        )
        .await;
        assert!(
            matches!(closed, Ok(Err(RemoteError::RateLimited))),
            "a closed bridge must end the connection, not remain a ready branch"
        );
    }

    #[tokio::test]
    async fn dropping_relay_owner_stops_instead_of_spinning_or_reconnecting() {
        let mut socket = futures_util::stream::pending();
        let (_pairing_tx, mut pairing) = mpsc::channel(1);
        let (_control_tx, mut tunnel_control) = mpsc::channel(1);
        let (_event_tx, mut events) = mpsc::channel(1);
        let (shutdown_tx, mut shutdown) = watch::channel(false);
        let (_outgoing_tx, mut outgoing) = mpsc::channel(1);
        let mut heartbeat = interval(HEARTBEAT);
        let mut health = interval(HEARTBEAT);
        drop(shutdown_tx);
        assert!(relay_stopped(&shutdown));
        assert!(matches!(
            next_relay_input(
                &mut socket,
                &mut pairing,
                &mut tunnel_control,
                &mut events,
                &mut shutdown,
                &mut outgoing,
                &mut heartbeat,
                &mut health,
            )
            .await,
            Ok(RelayInput::Shutdown)
        ));
    }

    #[test]
    fn overflowed_runtime_output_keeps_subscription_alive_for_later_events() {
        use super::super::events::{EventHub, EventType, EVENT_SUBSCRIBER_CAPACITY};
        let hub = EventHub::default();
        let subscription = hub.subscribe();
        for _ in 0..=EVENT_SUBSCRIBER_CAPACITY {
            hub.publish(
                EventType::RuntimeOutput,
                None,
                Some("session-a"),
                None,
                None,
                json!({}),
            );
        }
        // Drain what was buffered. Overflowed frames were dropped, but the
        // subscriber must still be connected so the relay bridge keeps running.
        for _ in 0..EVENT_SUBSCRIBER_CAPACITY {
            subscription.try_recv().unwrap();
        }
        assert!(matches!(
            subscription.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));

        let (sender, mut receiver) = mpsc::channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let bridge_stop = stop.clone();
        let bridge = std::thread::spawn(move || forward_events(subscription, sender, bridge_stop));
        let expected = hub.publish(
            EventType::RuntimeOutput,
            None,
            Some("session-b"),
            None,
            None,
            json!({}),
        );
        let received = tauri::async_runtime::block_on(async {
            timeout(Duration::from_secs(2), receiver.recv()).await
        });
        stop.store(true, Ordering::Release);
        drop(receiver);
        bridge.join().unwrap();
        assert_eq!(received.unwrap().unwrap(), expected);
    }

    #[test]
    fn remote_access_defaults_disabled_and_does_not_store_secret_in_config() {
        let dir = TempDir::new("remote-config");
        let config = load_config(dir.path()).unwrap();
        assert!(!config.enabled);
        assert_eq!(config.direct_port, DEFAULT_DIRECT_PORT);
        let encoded = serde_json::to_string(&config).unwrap();
        assert!(!encoded.contains("secret"));
    }

    #[test]
    fn enabling_remote_access_does_not_require_a_relay_url_argument() {
        let dir = TempDir::new("remote-direct-only");
        let config = enable(dir.path(), None, Some(6769)).unwrap();
        assert!(config.enabled);
        assert_eq!(config.direct_port, 6769);
        assert!(config.device_id.is_some());
    }

    #[test]
    fn relay_urls_must_be_wss() {
        assert!(validate_relay_url("ws://localhost:8787").is_err());
        assert!(validate_relay_url("wss://relay.example/ws").is_ok());
    }

    #[test]
    fn unchanged_relay_binding_keeps_the_live_socket() {
        let binding = RelayBinding {
            device_id: "desktop_a".into(),
            relay_url: "wss://relay.example".into(),
            access_token: Some("token".into()),
        };
        let same = RelayBinding {
            device_id: "desktop_a".into(),
            relay_url: "wss://relay.example".into(),
            access_token: Some("token".into()),
        };
        // The account poll re-asks for the same binding every few seconds; that
        // must not cycle the socket the phone is watching.
        assert!(!relay_restart_needed(true, Some(&binding), &same));
        // No socket at all, a changed token, or a new device still bind.
        assert!(relay_restart_needed(false, Some(&binding), &same));
        assert!(relay_restart_needed(true, None, &same));
        assert!(relay_restart_needed(
            true,
            Some(&binding),
            &RelayBinding {
                access_token: Some("refreshed".into()),
                ..same
            }
        ));
    }

    #[test]
    fn relay_liveness_requires_recent_inbound_activity() {
        assert!(!relay_liveness_expired(Duration::from_secs(59)));
        assert!(relay_liveness_expired(Duration::from_secs(60)));
        assert!(relay_liveness_expired(Duration::from_secs(120)));
    }

    #[test]
    fn relay_ping_alone_does_not_prove_liveness() {
        assert!(!relay_message_proves_liveness(&Message::Ping(
            Vec::new().into()
        )));
        assert!(!relay_message_proves_liveness(&Message::Close(None)));
        assert!(relay_message_proves_liveness(&Message::Pong(
            Vec::new().into()
        )));
        assert!(relay_message_proves_liveness(&Message::Text("ok".into())));
        assert!(relay_message_proves_liveness(&Message::Binary(
            vec![1].into()
        )));
    }

    #[test]
    fn reconnect_backoff_resets_only_after_stable_authenticated_traffic() {
        assert!(!relay_connection_is_stable(
            STABLE_CONNECTION_INTERVAL,
            false
        ));
        assert!(!relay_connection_is_stable(
            STABLE_CONNECTION_INTERVAL - Duration::from_millis(1),
            true
        ));
        assert!(relay_connection_is_stable(STABLE_CONNECTION_INTERVAL, true));
    }
}
