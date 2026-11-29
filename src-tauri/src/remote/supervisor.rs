//! Desktop remote-access lifecycle shared by relay and direct LAN transports.
//!
//! The supervisor deliberately owns one router instance. Relay obtains that
//! router through `RelayController::router()`, and Direct receives the exact
//! same `Arc`, so idempotency and in-flight admission survive transport changes.

use super::api::RemoteApi;
use super::device_registry::{DeviceMetadata, DeviceRegistry};
use super::diagnostics::{DiagnosticEvent, DirectDiagnostics};
use super::direct_server::{
    AuthenticatedPeer, DirectPayloadCallback, DirectServerConfig, DirectServerHandle,
};
use super::identity::DesktopIdentity;
use super::live_voice::LiveVoiceManager;
use super::protocol::{self, Operation, WireEnvelope};
use super::relay_client::{self, RelayController};
use super::router::{RemoteRequestContext, RemoteRouter, RequestAdmission};
use super::secure_channel::{ProtocolCompatibility, SECURE_CHANNEL_VERSION};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const TRUSTED_V2_RELAY_ENDPOINT: &str =
    "wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemoteAccessSnapshot {
    pub enabled: bool,
    pub configured: bool,
    pub device_id: Option<String>,
    pub relay_url: Option<String>,
    /// Legacy aggregate reachability field retained for older renderer clients.
    pub online: bool,
    pub relay_online: bool,
    pub direct_port: u16,
    /// True when the Direct listener is bound, even if address discovery is empty.
    pub direct_listener_ready: bool,
    /// True when at least one usable LAN endpoint can be put in a V2 offer.
    pub direct_pairing_available: bool,
    /// True when the trusted V2 Relay is online and can mint outer credential A.
    pub relay_pairing_available: bool,
    /// True when at least one secure transport can create a V2 offer.
    pub pairing_available: bool,
    pub pairing_modes: Vec<String>,
    pub local_ready: bool,
    pub local_endpoints: Vec<String>,
    pub identity_public_key: Option<String>,
    pub identity_fingerprint: Option<String>,
    pub protocol_version: u16,
    pub channel_version: u16,
    pub connected_device_ids: Vec<String>,
    pub connected_count: usize,
    pub diagnostics: Vec<DiagnosticEvent>,
    pub paired_devices: Vec<DeviceMetadata>,
    pub relay_error: Option<String>,
    pub direct_error: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectPairingSeed {
    pub client_device_id: String,
    pub device_credential: String,
    pub expires_at: u64,
    pub local_endpoints: Vec<String>,
    pub desktop_public_key: String,
    pub desktop_fingerprint: String,
    pub protocol_version: u16,
    pub channel_version: u16,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RelayPairingOffer {
    pub enabled: bool,
    pub endpoint: String,
    pub pairing_credential: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RemotePairingOfferV2 {
    #[serde(rename = "type")]
    pub offer_type: String,
    pub version: u16,
    pub desktop_id: String,
    pub desktop_name: Option<String>,
    pub secure_device_id: String,
    pub secure_credential: String,
    pub direct_candidates: Vec<String>,
    pub relay: RelayPairingOffer,
    pub server_public_key: String,
    pub server_fingerprint: String,
    pub protocol_version: u16,
    pub min_compatible_version: u16,
    pub secure_channel_version: u16,
    pub expires_at: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirectDeviceRevokeResult {
    pub revoked: bool,
    pub terminated_connections: usize,
    pub terminated_relay_clients: usize,
    pub relay_error: Option<String>,
}

struct DirectResources {
    identity: Arc<DesktopIdentity>,
    registry: Arc<DeviceRegistry>,
    diagnostics: Arc<DirectDiagnostics>,
    voice: Arc<LiveVoiceManager>,
}

struct EventBridge {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl EventBridge {
    fn stop(self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.thread.join();
    }
}

pub struct RemoteAccessController {
    relay: Arc<RelayController>,
    router: Arc<RemoteRouter>,
    direct: Arc<Mutex<Option<DirectServerHandle>>>,
    resources: Mutex<Option<DirectResources>>,
    bridge: Mutex<Option<EventBridge>>,
    relay_error: Mutex<Option<String>>,
    direct_error: Mutex<Option<String>>,
}

impl Default for RemoteAccessController {
    fn default() -> Self {
        let relay = Arc::new(RelayController::default());
        let router = relay.router();
        Self {
            relay,
            router,
            direct: Arc::new(Mutex::new(None)),
            resources: Mutex::new(None),
            bridge: Mutex::new(None),
            relay_error: Mutex::new(None),
            direct_error: Mutex::new(None),
        }
    }
}

impl RemoteAccessController {
    pub async fn start(
        &self,
        root: PathBuf,
        api: Arc<RemoteApi>,
        supabase_access_token: Option<String>,
        app: tauri::AppHandle,
    ) -> Result<(), String> {
        let config = relay_client::load_config(&root)?;
        if !config.enabled {
            return Ok(());
        }

        if let Err(error) = self
            .ensure_direct(root.clone(), api.clone(), app.clone(), config.direct_port)
            .await
        {
            // Direct and Relay are independent candidates. Keep the enabled
            // state alive so a usable Relay can still offer pairing, and let
            // the status DTO expose the concrete Direct failure.
            self.set_direct_error(Some(error));
        }

        if config.relay_url.is_none() {
            self.relay.shutdown();
            self.set_relay_error(None);
        } else if let Err(error) = self.bind_relay_secure_resources() {
            self.set_relay_error(Some(format!(
                "Relay secure resources are unavailable: {error}"
            )));
        } else {
            match self.relay.start(root, api, supabase_access_token, app) {
                Ok(()) => self.set_relay_error(None),
                Err(error) => {
                    // Direct access is independent of account/relay health. A
                    // relay failure is diagnostic and must not tear Direct down.
                    self.set_relay_error(Some(error));
                }
            }
        }
        Ok(())
    }

    pub fn restart_relay(
        &self,
        root: PathBuf,
        api: Arc<RemoteApi>,
        supabase_access_token: Option<String>,
        app: tauri::AppHandle,
    ) -> Result<(), String> {
        let config = relay_client::load_config(&root)?;
        if !config.enabled || config.relay_url.is_none() {
            self.relay.shutdown();
            self.set_relay_error(None);
            return Ok(());
        }
        if let Err(error) = self.bind_relay_secure_resources() {
            let message = format!(
                "Remote relay secure resources are unavailable; refusing to start relay V2 unbound: {error}"
            );
            self.set_relay_error(Some(message.clone()));
            return Err(message);
        }
        let result = self.relay.start(root, api, supabase_access_token, app);
        match &result {
            Ok(()) => self.set_relay_error(None),
            Err(error) => self.set_relay_error(Some(error.clone())),
        }
        result
    }

    pub fn shutdown_relay(&self) {
        self.relay.shutdown();
    }

    pub async fn create_relay_pairing(
        &self,
    ) -> Result<super::protocol::PairingCredentialPayload, String> {
        self.relay.create_pairing().await
    }

    pub async fn shutdown(&self) {
        self.relay.shutdown();
        let bridge = self.bridge.lock().ok().and_then(|mut slot| slot.take());
        if let Some(bridge) = bridge {
            let _ = tauri::async_runtime::spawn_blocking(move || bridge.stop()).await;
        }
        let handle = self.direct.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            handle.shutdown().await;
        }
        if let Some(resources) = self.resources.lock().ok().and_then(|mut slot| slot.take()) {
            resources.voice.shutdown();
        }
    }

    pub fn shutdown_detached(&self) {
        self.relay.shutdown();
        if let Some(bridge) = self.bridge.lock().ok().and_then(|mut slot| slot.take()) {
            bridge.stop.store(true, Ordering::Release);
        }
        let handle = self.direct.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            tauri::async_runtime::spawn(async move {
                handle.shutdown().await;
            });
        }
        if let Some(resources) = self.resources.lock().ok().and_then(|mut slot| slot.take()) {
            resources.voice.shutdown();
        }
    }

    pub fn snapshot(&self, root: &Path) -> Result<RemoteAccessSnapshot, String> {
        let config = relay_client::load_config(root)?;
        let relay_online = self.relay.online();
        let mut direct_listener_ready = false;
        let mut local_endpoints = Vec::new();
        let mut connected_device_ids = Vec::new();
        let mut connected_count = 0;
        let mut discovery_error = None;
        if let Ok(slot) = self.direct.lock() {
            if let Some(handle) = slot.as_ref() {
                direct_listener_ready = true;
                match handle.advertised_endpoints() {
                    Ok(endpoints) => local_endpoints = endpoints,
                    Err(error) => {
                        discovery_error = Some(format!(
                            "Direct listener is running, but LAN address discovery failed: {error}"
                        ));
                    }
                }
                connected_device_ids = handle.connected_device_ids();
                connected_count = handle.connection_count();
            }
        }

        if direct_listener_ready {
            self.set_direct_error(discovery_error.clone().or_else(|| {
                if local_endpoints.is_empty() {
                    Some("Direct listener is running, but no usable LAN address was found.".into())
                } else {
                    None
                }
            }));
        }
        let direct_pairing_available = direct_listener_ready && !local_endpoints.is_empty();
        let relay_pairing_available =
            trusted_v2_relay_endpoint(config.relay_url.as_deref()).is_some() && relay_online;
        let mut pairing_modes = Vec::new();
        if direct_pairing_available {
            pairing_modes.push("direct".to_string());
        }
        if relay_pairing_available {
            pairing_modes.push("relay".to_string());
        }
        let pairing_available =
            config.enabled && config.device_id.is_some() && !pairing_modes.is_empty();

        let (identity_public_key, identity_fingerprint, diagnostics, paired_devices) = self
            .resources
            .lock()
            .ok()
            .and_then(|resources| {
                resources.as_ref().map(|resources| {
                    (
                        Some(resources.identity.public_key_b64()),
                        Some(resources.identity.fingerprint()),
                        resources.diagnostics.snapshot(),
                        resources.registry.list().unwrap_or_default(),
                    )
                })
            })
            .unwrap_or_else(|| {
                let paired_devices = DeviceRegistry::load(root)
                    .ok()
                    .and_then(|registry| registry.list().ok())
                    .unwrap_or_default();
                (None, None, Vec::new(), paired_devices)
            });

        let relay_error = self.relay_error.lock().ok().and_then(|error| error.clone());
        let direct_error = self
            .direct_error
            .lock()
            .ok()
            .and_then(|error| error.clone());
        let last_error = if pairing_available {
            None
        } else {
            match (direct_error.clone(), relay_error.clone()) {
                (Some(direct), Some(relay)) => Some(format!("{direct} · {relay}")),
                (Some(error), None) | (None, Some(error)) => Some(error),
                (None, None) if config.enabled => {
                    Some("No usable secure pairing transport is available.".to_string())
                }
                _ => None,
            }
        };

        Ok(RemoteAccessSnapshot {
            enabled: config.enabled,
            configured: config.enabled && config.device_id.is_some(),
            device_id: config.device_id,
            relay_url: config.relay_url,
            online: direct_pairing_available || relay_online,
            relay_online,
            direct_port: config.direct_port,
            direct_listener_ready,
            direct_pairing_available,
            relay_pairing_available,
            pairing_available,
            pairing_modes,
            local_ready: direct_pairing_available,
            local_endpoints,
            identity_public_key,
            identity_fingerprint,
            protocol_version: protocol::PROTOCOL_VERSION,
            channel_version: SECURE_CHANNEL_VERSION,
            connected_device_ids,
            connected_count,
            diagnostics,
            paired_devices,
            relay_error,
            direct_error,
            last_error,
        })
    }

    pub fn issue_direct_pairing(&self, name: Option<String>) -> Result<DirectPairingSeed, String> {
        let local_endpoints = self
            .advertised_direct_endpoints()?
            .filter(|endpoints| !endpoints.is_empty())
            .ok_or_else(|| "Direct remote access is not ready.".to_string())?;
        self.issue_pairing_seed(name, local_endpoints)
    }

    fn issue_pairing_seed(
        &self,
        name: Option<String>,
        local_endpoints: Vec<String>,
    ) -> Result<DirectPairingSeed, String> {
        let resources = self
            .resources
            .lock()
            .map_err(|_| "Direct remote access state is unavailable.".to_string())?;
        let resources = resources
            .as_ref()
            .ok_or_else(|| "Direct remote access is not ready.".to_string())?;
        let issued = resources
            .registry
            .issue_pairing_device(
                name.unwrap_or_else(|| "iPhone".to_string()),
                vec!["remote".into()],
            )
            .map_err(|error| error.to_string())?;
        Ok(DirectPairingSeed {
            client_device_id: issued.device.device_id,
            device_credential: issued.pairing_credential,
            expires_at: issued.expires_at_ms,
            local_endpoints,
            desktop_public_key: resources.identity.public_key_b64(),
            desktop_fingerprint: resources.identity.fingerprint(),
            protocol_version: protocol::PROTOCOL_VERSION,
            channel_version: SECURE_CHANNEL_VERSION,
        })
    }

    fn advertised_direct_endpoints(&self) -> Result<Option<Vec<String>>, String> {
        let slot = self
            .direct
            .lock()
            .map_err(|_| "Direct remote access state is unavailable.".to_string())?;
        let Some(handle) = slot.as_ref() else {
            return Ok(None);
        };
        handle
            .advertised_endpoints()
            .map(Some)
            .map_err(|error| format!("Direct LAN address discovery failed: {error}"))
    }

    pub async fn create_pairing_offer_v2(
        &self,
        root: &Path,
        client_name: Option<String>,
        desktop_name: Option<String>,
    ) -> Result<RemotePairingOfferV2, String> {
        let config = relay_client::load_config(root)?;
        if !config.enabled {
            return Err("Remote access is disabled.".to_string());
        }
        let desktop_id = config
            .device_id
            .clone()
            .ok_or_else(|| "Remote desktop identity is not configured.".to_string())?;
        let relay_endpoint = trusted_v2_relay_endpoint(config.relay_url.as_deref());
        let mut relay_pairing = None;
        if relay_endpoint.is_some() && self.relay.online() {
            match self.relay.create_pairing().await {
                Ok(pairing) => relay_pairing = Some(pairing),
                Err(error) => self.set_relay_error(Some(error)),
            }
        }

        let local_endpoints = match self.advertised_direct_endpoints() {
            Ok(Some(endpoints)) => endpoints,
            Ok(None) => Vec::new(),
            Err(error) => {
                self.set_direct_error(Some(error));
                Vec::new()
            }
        };
        let direct_available = !local_endpoints.is_empty();
        let relay_available = relay_endpoint.is_some() && relay_pairing.is_some();
        if !direct_available && !relay_available {
            return Err(self
                .snapshot(root)?
                .last_error
                .unwrap_or_else(|| "No usable secure pairing transport is available.".into()));
        }
        let direct = self.issue_pairing_seed(client_name, local_endpoints)?;

        Ok(build_pairing_offer_v2(
            desktop_id,
            desktop_name,
            direct,
            relay_endpoint,
            relay_pairing,
        ))
    }

    pub async fn revoke_direct_device(
        &self,
        root: &Path,
        device_id: &str,
    ) -> Result<DirectDeviceRevokeResult, String> {
        let revoked = if let Some(registry) = self.resources.lock().ok().and_then(|resources| {
            resources
                .as_ref()
                .map(|resources| resources.registry.clone())
        }) {
            registry
                .revoke(device_id)
                .map_err(|error| error.to_string())?
        } else {
            DeviceRegistry::load(root)
                .map_err(|error| error.to_string())?
                .revoke(device_id)
                .map_err(|error| error.to_string())?
        };
        let terminated_connections = if revoked {
            self.direct
                .lock()
                .ok()
                .and_then(|slot| {
                    slot.as_ref()
                        .map(|handle| handle.terminate_device(device_id))
                })
                .unwrap_or(0)
        } else {
            0
        };
        let (terminated_relay_clients, relay_error) = if revoked {
            match self.relay.revoke_mapped_outer_clients(device_id).await {
                Ok(count) => (count, None),
                Err(error) => (0, Some(error)),
            }
        } else {
            (0, None)
        };
        Ok(DirectDeviceRevokeResult {
            revoked,
            terminated_connections,
            terminated_relay_clients,
            relay_error,
        })
    }

    fn direct_secure_resources(
        &self,
    ) -> Result<(Arc<DesktopIdentity>, Arc<DeviceRegistry>), String> {
        self.resources
            .lock()
            .map_err(|_| "Direct remote access state is unavailable.".to_string())?
            .as_ref()
            .map(|resources| (resources.identity.clone(), resources.registry.clone()))
            .ok_or_else(|| {
                "Direct secure identity and device registry are not initialized.".to_string()
            })
    }

    fn bind_relay_secure_resources(&self) -> Result<(), String> {
        let (identity, registry) = self.direct_secure_resources()?;
        self.relay.bind_secure_resources(identity, registry)
    }

    async fn ensure_direct(
        &self,
        root: PathBuf,
        api: Arc<RemoteApi>,
        app: tauri::AppHandle,
        port: u16,
    ) -> Result<(), String> {
        let already_ready = self
            .direct
            .lock()
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .map(|handle| handle.local_addr().port() == port)
            })
            .unwrap_or(false);
        if already_ready {
            self.set_direct_error(None);
            return Ok(());
        }

        self.shutdown_direct_only().await;

        let root_for_load = root.clone();
        let loaded = tauri::async_runtime::spawn_blocking(move || {
            let identity = DesktopIdentity::load_or_create(&root_for_load)
                .map_err(|error| error.to_string())?;
            let registry =
                DeviceRegistry::load(&root_for_load).map_err(|error| error.to_string())?;
            Ok::<_, String>((Arc::new(identity), Arc::new(registry)))
        })
        .await
        .map_err(|_| "Direct remote access identity setup failed.".to_string())??;
        let (identity, registry) = loaded;
        let diagnostics = Arc::new(DirectDiagnostics::default());
        let voice = Arc::new(LiveVoiceManager::new(api.event_hub()));
        let callback = direct_callback(
            self.router.clone(),
            self.relay.clone(),
            app,
            api.clone(),
            voice.clone(),
        );
        let config = DirectServerConfig {
            port,
            bind_lan: true,
            compatibility: ProtocolCompatibility::new(protocol::PROTOCOL_VERSION, 1),
            ..DirectServerConfig::default()
        };

        // Identity/registry initialization is shared by Direct and Relay.
        // Store it before attempting the socket bind so a Direct bind failure
        // does not prevent a valid Relay-only pairing path.
        if let Ok(mut resources) = self.resources.lock() {
            *resources = Some(DirectResources {
                identity: identity.clone(),
                registry: registry.clone(),
                diagnostics: diagnostics.clone(),
                voice: voice.clone(),
            });
        } else {
            voice.shutdown();
            return Err("Direct remote access state is unavailable.".to_string());
        }

        match DirectServerHandle::start(
            config,
            identity.clone(),
            registry.clone(),
            callback,
            diagnostics.clone(),
        )
        .await
        {
            Ok(handle) => {
                if let Ok(mut slot) = self.direct.lock() {
                    *slot = Some(handle);
                } else {
                    voice.shutdown();
                    let _ = self.resources.lock().map(|mut resources| resources.take());
                    return Err("Direct remote access state is unavailable.".to_string());
                }
                self.start_event_bridge(api.event_hub());
                self.set_direct_error(None);
                Ok(())
            }
            Err(error) => {
                let message = format!("Direct remote access listener could not start: {error}");
                self.set_direct_error(Some(message.clone()));
                Err(message)
            }
        }
    }

    async fn shutdown_direct_only(&self) {
        let bridge = self.bridge.lock().ok().and_then(|mut slot| slot.take());
        if let Some(bridge) = bridge {
            let _ = tauri::async_runtime::spawn_blocking(move || bridge.stop()).await;
        }
        let handle = self.direct.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            handle.shutdown().await;
        }
        if let Some(resources) = self.resources.lock().ok().and_then(|mut slot| slot.take()) {
            resources.voice.shutdown();
        }
    }

    fn start_event_bridge(&self, events: Arc<super::events::EventHub>) {
        let subscription = events.subscribe();
        let direct = self.direct.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !thread_stop.load(Ordering::Acquire) {
                match subscription.recv_timeout(Duration::from_millis(250)) {
                    Ok(event) => {
                        let envelope = WireEnvelope::Event(event.into());
                        let Ok(encoded) = serde_json::to_vec(&envelope) else {
                            continue;
                        };
                        if let Ok(slot) = direct.lock() {
                            if let Some(handle) = slot.as_ref() {
                                let _ = handle.broadcast(&encoded);
                            }
                        }
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        if let Ok(mut bridge) = self.bridge.lock() {
            *bridge = Some(EventBridge { stop, thread });
        }
    }

    fn set_relay_error(&self, next: Option<String>) {
        if let Ok(mut error) = self.relay_error.lock() {
            *error = next;
        }
    }

    fn set_direct_error(&self, next: Option<String>) {
        if let Ok(mut error) = self.direct_error.lock() {
            *error = next;
        }
    }
}

fn direct_callback(
    router: Arc<RemoteRouter>,
    relay: Arc<RelayController>,
    app: tauri::AppHandle,
    api: Arc<RemoteApi>,
    voice: Arc<LiveVoiceManager>,
) -> DirectPayloadCallback {
    Arc::new(move |peer: AuthenticatedPeer, plaintext: Vec<u8>| {
        let router = router.clone();
        let relay = relay.clone();
        let app = app.clone();
        let api = api.clone();
        let voice = voice.clone();
        Box::pin(async move {
            let envelope = protocol::decode(&plaintext).map_err(|error| error.to_string())?;
            let WireEnvelope::Request(request) = envelope else {
                return Err("Direct transport accepts request envelopes only.".to_string());
            };
            let is_voice_stream = request.operation == Operation::VoiceSessionAudio;
            let admission = if request.operation == Operation::DesktopPairingCreate {
                router.admit_direct_maintenance_mutation(&request)
            } else {
                router.admit(&request)
            };
            match admission {
                RequestAdmission::Immediate(response) => serde_json::to_vec(&response)
                    .map(Some)
                    .map_err(|_| "Direct response encoding failed.".to_string()),
                RequestAdmission::Drop => Ok(None),
                RequestAdmission::Dispatch(permit) => {
                    if request.operation == Operation::DesktopPairingCreate {
                        let response = match relay.create_pairing().await {
                            Ok(pairing) => {
                                protocol::response(&request, pairing).unwrap_or_else(|_| {
                                    protocol::error(&request, super::errors::RemoteError::Internal)
                                })
                            }
                            Err(error) => {
                                protocol::error(&request, map_direct_relay_pairing_error(&error))
                            }
                        };
                        router.finish(permit, Some(&response));
                        return serde_json::to_vec(&response)
                            .map(Some)
                            .map_err(|_| "Direct response encoding failed.".to_string());
                    }
                    let context = RemoteRequestContext::direct(peer.device_id);
                    let response = router
                        .dispatch(&app, &api, &voice, &context, &request)
                        .await;
                    if is_voice_stream {
                        router.finish(permit, None);
                        Ok(None)
                    } else {
                        router.finish(permit, Some(&response));
                        serde_json::to_vec(&response)
                            .map(Some)
                            .map_err(|_| "Direct response encoding failed.".to_string())
                    }
                }
            }
        })
    })
}

fn map_direct_relay_pairing_error(error: &str) -> super::errors::RemoteError {
    if error.contains("authentication") {
        super::errors::RemoteError::AuthenticationFailed
    } else {
        super::errors::RemoteError::DeviceOffline
    }
}

fn trusted_v2_relay_endpoint(configured: Option<&str>) -> Option<String> {
    match configured {
        Some(TRUSTED_V2_RELAY_ENDPOINT) => Some(TRUSTED_V2_RELAY_ENDPOINT.to_string()),
        Some(value) if value == format!("{TRUSTED_V2_RELAY_ENDPOINT}/") => {
            Some(TRUSTED_V2_RELAY_ENDPOINT.to_string())
        }
        _ => None,
    }
}

fn build_pairing_offer_v2(
    desktop_id: String,
    desktop_name: Option<String>,
    direct: DirectPairingSeed,
    relay_endpoint: Option<String>,
    relay_pairing: Option<super::protocol::PairingCredentialPayload>,
) -> RemotePairingOfferV2 {
    let relay_pairing_credential = relay_pairing
        .as_ref()
        .map(|pairing| pairing.credential.clone());
    let expires_at = relay_pairing
        .as_ref()
        .map(|pairing| direct.expires_at.min(pairing.expires_at))
        .unwrap_or(direct.expires_at);
    // A Relay endpoint without the freshly minted outer credential is not a
    // usable initial-pairing path. Keep Relay disabled and omit only A; a
    // trusted optional origin lets iOS provision A later over authenticated
    // Direct without advertising fake or incomplete Relay credentials.
    let relay_enabled = relay_endpoint.is_some() && relay_pairing.is_some();
    let relay_endpoint = relay_endpoint.unwrap_or_default();
    RemotePairingOfferV2 {
        offer_type: "proofstack.remote.pair".to_string(),
        version: 2,
        desktop_id,
        desktop_name,
        secure_device_id: direct.client_device_id,
        secure_credential: direct.device_credential,
        direct_candidates: direct.local_endpoints,
        relay: RelayPairingOffer {
            enabled: relay_enabled,
            endpoint: relay_endpoint,
            pairing_credential: relay_pairing_credential,
        },
        server_public_key: direct.desktop_public_key,
        server_fingerprint: direct.desktop_fingerprint,
        protocol_version: direct.protocol_version,
        min_compatible_version: 1,
        secure_channel_version: direct.channel_version,
        expires_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn supervisor_uses_the_exact_relay_router_instance() {
        let controller = RemoteAccessController::default();
        let relay_router = controller.relay.router();
        assert!(Arc::ptr_eq(&controller.router, &relay_router));
    }

    #[test]
    fn direct_resource_helper_returns_the_same_arcs() {
        let root = std::env::temp_dir().join(format!(
            "proofstack-supervisor-bind-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        let identity = Arc::new(DesktopIdentity::from_secret([9; 32]).unwrap());
        let registry = Arc::new(DeviceRegistry::load(&root).unwrap());
        let controller = RemoteAccessController::default();
        *controller.resources.lock().unwrap() = Some(DirectResources {
            identity: identity.clone(),
            registry: registry.clone(),
            diagnostics: Arc::new(DirectDiagnostics::default()),
            voice: Arc::new(LiveVoiceManager::new(Arc::new(
                super::super::events::EventHub::default(),
            ))),
        });
        let (cloned_identity, cloned_registry) = controller.direct_secure_resources().unwrap();
        assert!(Arc::ptr_eq(&identity, &cloned_identity));
        assert!(Arc::ptr_eq(&registry, &cloned_registry));
        controller.bind_relay_secure_resources().unwrap();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn snapshot_protocol_versions_match_wire_and_channel() {
        assert_eq!(protocol::PROTOCOL_VERSION, 1);
        assert_eq!(SECURE_CHANNEL_VERSION, 1);
    }

    #[test]
    fn v2_pairing_offer_can_be_lan_only() {
        let direct = DirectPairingSeed {
            client_device_id: "secure-device".into(),
            device_credential: "one-time-secret".into(),
            expires_at: 55,
            local_endpoints: vec!["ws://192.0.2.5:6768".into()],
            desktop_public_key: "public-key".into(),
            desktop_fingerprint: "fingerprint".into(),
            protocol_version: 1,
            channel_version: 1,
        };
        let offer = build_pairing_offer_v2(
            "desktop_00000000-0000-0000-0000-000000000001".into(),
            Some("FlagForge AI Mac".into()),
            direct,
            None,
            None,
        );
        assert_eq!(offer.version, 2);
        assert!(!offer.relay.enabled);
        assert_eq!(offer.relay.endpoint, "");
        assert_eq!(offer.relay.pairing_credential, None);
        assert_eq!(offer.expires_at, 55);
        assert_eq!(offer.secure_credential, "one-time-secret");
        let encoded = serde_json::to_string(&offer).unwrap();
        let serialized: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(serialized["relay"]["enabled"], false);
        assert_eq!(serialized["relay"]["endpoint"], "");
        assert!(encoded.contains("secureCredential"));
        assert!(!encoded.contains("resumeCredential"));
    }

    #[test]
    fn v2_pairing_offer_can_be_relay_only() {
        let direct = DirectPairingSeed {
            client_device_id: "secure-device".into(),
            device_credential: "one-time-secret".into(),
            expires_at: 55,
            local_endpoints: Vec::new(),
            desktop_public_key: "public-key".into(),
            desktop_fingerprint: "fingerprint".into(),
            protocol_version: 1,
            channel_version: 1,
        };
        let offer = build_pairing_offer_v2(
            "desktop_00000000-0000-0000-0000-000000000001".into(),
            None,
            direct,
            Some(TRUSTED_V2_RELAY_ENDPOINT.to_string()),
            Some(super::super::protocol::PairingCredentialPayload {
                credential: "outer-one-time-a".into(),
                expires_at: 44,
            }),
        );
        assert!(offer.direct_candidates.is_empty());
        assert!(offer.relay.enabled);
        assert_eq!(offer.relay.endpoint, TRUSTED_V2_RELAY_ENDPOINT);
        assert_eq!(
            offer.relay.pairing_credential.as_deref(),
            Some("outer-one-time-a")
        );
        assert_eq!(offer.expires_at, 44);
    }

    #[test]
    fn v2_pairing_offer_keeps_trusted_optional_relay_without_outer_credential() {
        let offer = build_pairing_offer_v2(
            "desktop_00000000-0000-0000-0000-000000000001".into(),
            None,
            DirectPairingSeed {
                client_device_id: "secure-device".into(),
                device_credential: "one-time-secret".into(),
                expires_at: 55,
                local_endpoints: vec!["ws://192.0.2.5:6768".into()],
                desktop_public_key: "public-key".into(),
                desktop_fingerprint: "fingerprint".into(),
                protocol_version: 1,
                channel_version: 1,
            },
            Some(TRUSTED_V2_RELAY_ENDPOINT.to_string()),
            None,
        );
        assert!(!offer.relay.enabled);
        assert_eq!(offer.relay.endpoint, TRUSTED_V2_RELAY_ENDPOINT);
        assert_eq!(offer.relay.pairing_credential, None);
    }

    #[test]
    fn trusted_v2_relay_root_slash_is_canonicalized() {
        assert_eq!(
            trusted_v2_relay_endpoint(Some(&format!("{TRUSTED_V2_RELAY_ENDPOINT}/"))),
            Some(TRUSTED_V2_RELAY_ENDPOINT.to_string())
        );
        assert_eq!(
            trusted_v2_relay_endpoint(Some(TRUSTED_V2_RELAY_ENDPOINT)),
            Some(TRUSTED_V2_RELAY_ENDPOINT.to_string())
        );
    }

    #[test]
    fn untrusted_or_non_root_relay_is_omitted_from_v2_offer() {
        for configured in [
            "wss://relay.example.com",
            "wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev/ws",
            "wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev/?x=1",
            "wss://proofstack-remote-relay.proofstack-remote-relay.workers.dev.evil.example",
        ] {
            assert_eq!(trusted_v2_relay_endpoint(Some(configured)), None);
        }

        let offer = build_pairing_offer_v2(
            "desktop_00000000-0000-0000-0000-000000000001".into(),
            None,
            DirectPairingSeed {
                client_device_id: "secure-device".into(),
                device_credential: "one-time-secret".into(),
                expires_at: 55,
                local_endpoints: vec!["ws://192.0.2.5:6768".into()],
                desktop_public_key: "public-key".into(),
                desktop_fingerprint: "fingerprint".into(),
                protocol_version: 1,
                channel_version: 1,
            },
            trusted_v2_relay_endpoint(Some("wss://relay.example.com")),
            None,
        );
        assert!(!offer.relay.enabled);
        assert_eq!(offer.relay.endpoint, "");
        assert_eq!(offer.relay.pairing_credential, None);
    }

    #[tokio::test]
    async fn revoke_persists_even_when_relay_is_offline() {
        let root = std::env::temp_dir().join(format!(
            "proofstack-supervisor-revoke-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).unwrap();
        let registry = DeviceRegistry::load(&root).unwrap();
        let issued = registry
            .issue_pairing_device("Phone", vec!["remote".into()])
            .unwrap();
        let controller = RemoteAccessController::default();
        let result = controller
            .revoke_direct_device(&root, &issued.device.device_id)
            .await
            .unwrap();
        assert!(result.revoked);
        assert_eq!(result.terminated_connections, 0);
        assert_eq!(result.terminated_relay_clients, 0);
        assert_eq!(
            result.relay_error.as_deref(),
            Some("Remote relay is offline.")
        );
        assert!(DeviceRegistry::load(&root)
            .unwrap()
            .is_revoked(&issued.device.device_id)
            .unwrap());
        let _ = fs::remove_dir_all(root);
    }
}
