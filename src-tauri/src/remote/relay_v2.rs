//! End-to-end encrypted Relay Tunnel V2 framing and secure-session state.
//!
//! Cloudflare owns the outer client credential and routing identity. This
//! module deliberately treats that `clientId` as routing metadata only: the
//! authenticated FlagForge AI identity is the device id proven inside the shared
//! [`secure_channel`] handshake.

use super::device_registry::DeviceRegistry;
use super::errors::RemoteError;
use super::identity::DesktopIdentity;
use super::protocol::{self, ErrorEnvelope, RequestEnvelope, WireEnvelope};
use super::secure_channel::{
    AuthenticatedChannel, ClientAuthMode, CloseReasonCode, CredentialVerification,
    PendingServerHandshake, ProtocolCompatibility, ServerHandshake, DEFAULT_MAX_FRAMES,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const TUNNEL_PROTOCOL_VERSION: u16 = 2;
pub const MAX_TUNNEL_MESSAGE_BYTES: usize = 384 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClientTunnelPhase {
    ClientHello,
    ClientAuth,
    Request,
    Stream,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DesktopTunnelPhase {
    ServerHello,
    ServerAuth,
    Response,
    Event,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForwardedClientTunnelEnvelope {
    pub version: u16,
    pub kind: String,
    pub phase: ClientTunnelPhase,
    pub id: String,
    pub epoch: String,
    pub body: String,
    pub client_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesktopTunnelEnvelope {
    pub version: u16,
    pub kind: String,
    pub phase: DesktopTunnelPhase,
    pub id: String,
    pub epoch: String,
    pub body: String,
    pub client_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelErrorEnvelope {
    pub version: u16,
    pub kind: String,
    pub id: String,
    pub epoch: Option<String>,
    pub error: TunnelErrorCode,
    pub retryable: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TunnelErrorCode {
    InvalidTunnel,
    TunnelEpochMismatch,
    TunnelDuplicate,
    TunnelRateLimited,
    DeviceOffline,
    TunnelReset,
    ClientNotFound,
    PermissionDenied,
    MessageTooLarge,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelControlResult {
    pub version: u16,
    pub kind: String,
    pub action: TunnelControlAction,
    pub id: String,
    pub client_id: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TunnelControlAction {
    RevokeClient,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelControl {
    pub version: u16,
    pub kind: String,
    pub action: TunnelControlAction,
    pub id: String,
    pub client_id: String,
}

impl TunnelControl {
    pub fn revoke_client(client_id: String) -> Self {
        Self {
            version: TUNNEL_PROTOCOL_VERSION,
            kind: "tunnel_control".to_string(),
            action: TunnelControlAction::RevokeClient,
            id: uuid::Uuid::new_v4().to_string(),
            client_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InboundTunnelMessage {
    Tunnel(ForwardedClientTunnelEnvelope),
    Error(TunnelErrorEnvelope),
    ControlResult(TunnelControlResult),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelDecodeError {
    MessageTooLarge,
    InvalidTunnel,
}

/// Returns `Ok(None)` for a non-V2 payload so the caller can use the unchanged
/// V1 decoder. Any object explicitly marked `version: 2` is parsed strictly.
pub fn decode_if_v2(bytes: &[u8]) -> Result<Option<InboundTunnelMessage>, TunnelDecodeError> {
    if bytes.len() > MAX_TUNNEL_MESSAGE_BYTES {
        return Err(TunnelDecodeError::MessageTooLarge);
    }
    let value: Value = match serde_json::from_slice(bytes) {
        Ok(value) => value,
        Err(_) => return Ok(None),
    };
    let Some(object) = value.as_object() else {
        return Ok(None);
    };
    if object.get("version").and_then(Value::as_u64) != Some(u64::from(TUNNEL_PROTOCOL_VERSION)) {
        return Ok(None);
    }
    let kind = object
        .get("kind")
        .and_then(Value::as_str)
        .ok_or(TunnelDecodeError::InvalidTunnel)?;
    let message = match kind {
        "tunnel" => InboundTunnelMessage::Tunnel(
            serde_json::from_value(value).map_err(|_| TunnelDecodeError::InvalidTunnel)?,
        ),
        "tunnel_error" => InboundTunnelMessage::Error(
            serde_json::from_value(value).map_err(|_| TunnelDecodeError::InvalidTunnel)?,
        ),
        "tunnel_control_result" => InboundTunnelMessage::ControlResult(
            serde_json::from_value(value).map_err(|_| TunnelDecodeError::InvalidTunnel)?,
        ),
        _ => return Err(TunnelDecodeError::InvalidTunnel),
    };
    validate_inbound(&message)?;
    Ok(Some(message))
}

fn validate_inbound(message: &InboundTunnelMessage) -> Result<(), TunnelDecodeError> {
    match message {
        InboundTunnelMessage::Tunnel(envelope) => {
            if envelope.version != TUNNEL_PROTOCOL_VERSION
                || envelope.kind != "tunnel"
                || !valid_identifier(&envelope.id)
                || !valid_identifier(&envelope.epoch)
                || !valid_client_id(&envelope.client_id)
            {
                return Err(TunnelDecodeError::InvalidTunnel);
            }
        }
        InboundTunnelMessage::Error(envelope) => {
            if envelope.version != TUNNEL_PROTOCOL_VERSION
                || envelope.kind != "tunnel_error"
                || !valid_identifier(&envelope.id)
                || envelope
                    .epoch
                    .as_deref()
                    .is_some_and(|epoch| !valid_identifier(epoch))
            {
                return Err(TunnelDecodeError::InvalidTunnel);
            }
        }
        InboundTunnelMessage::ControlResult(result) => {
            if result.version != TUNNEL_PROTOCOL_VERSION
                || result.kind != "tunnel_control_result"
                || !result.ok
                || !valid_identifier(&result.id)
                || !valid_client_id(&result.client_id)
            {
                return Err(TunnelDecodeError::InvalidTunnel);
            }
        }
    }
    Ok(())
}

pub fn encode_desktop_tunnel(
    envelope: &DesktopTunnelEnvelope,
) -> Result<String, TunnelDecodeError> {
    let encoded = serde_json::to_string(envelope).map_err(|_| TunnelDecodeError::InvalidTunnel)?;
    if encoded.len() > MAX_TUNNEL_MESSAGE_BYTES {
        return Err(TunnelDecodeError::MessageTooLarge);
    }
    Ok(encoded)
}

pub fn encode_tunnel_control(control: &TunnelControl) -> Result<String, TunnelDecodeError> {
    let encoded = serde_json::to_string(control).map_err(|_| TunnelDecodeError::InvalidTunnel)?;
    if encoded.len() > MAX_TUNNEL_MESSAGE_BYTES {
        return Err(TunnelDecodeError::MessageTooLarge);
    }
    Ok(encoded)
}

fn valid_identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128
}

fn valid_client_id(value: &str) -> bool {
    valid_identifier(value) && value.starts_with("client_")
}

struct PendingSession {
    epoch: String,
    pending: PendingServerHandshake,
}

struct AuthenticatedSession {
    epoch: String,
    secure_device_id: String,
    channel: Arc<Mutex<AuthenticatedChannel>>,
}

enum ClientSession {
    Pending(PendingSession),
    Authenticated(AuthenticatedSession),
}

impl ClientSession {
    fn epoch(&self) -> &str {
        match self {
            Self::Pending(session) => &session.epoch,
            Self::Authenticated(session) => &session.epoch,
        }
    }
}

#[derive(Clone)]
pub struct TunnelRoute {
    client_id: String,
    epoch: String,
    secure_device_id: String,
    channel: Arc<Mutex<AuthenticatedChannel>>,
}

impl TunnelRoute {
    pub fn secure_device_id(&self) -> &str {
        &self.secure_device_id
    }
}

pub struct DecryptedTunnelRequest {
    pub request: RequestEnvelope,
    pub route: TunnelRoute,
    pub streaming: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunnelSessionError {
    InvalidTunnel,
    InvalidInner,
    SecureRejected(CloseReasonCode),
    Storage,
}

pub struct RelayTunnelV2 {
    identity: Arc<DesktopIdentity>,
    registry: Arc<DeviceRegistry>,
    sessions: Mutex<HashMap<String, ClientSession>>,
}

impl RelayTunnelV2 {
    pub fn new(identity: Arc<DesktopIdentity>, registry: Arc<DeviceRegistry>) -> Self {
        Self {
            identity,
            registry,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn reset_sessions(&self) {
        if let Ok(mut sessions) = self.sessions.lock() {
            sessions.clear();
        }
    }

    pub fn handle_client_hello(
        &self,
        envelope: &ForwardedClientTunnelEnvelope,
    ) -> Result<Option<DesktopTunnelEnvelope>, TunnelSessionError> {
        if envelope.phase != ClientTunnelPhase::ClientHello {
            return Err(TunnelSessionError::InvalidTunnel);
        }
        let (server_hello, pending) = ServerHandshake::begin(
            &self.identity,
            envelope.body.as_bytes(),
            ProtocolCompatibility::new(protocol::PROTOCOL_VERSION, 1),
            DEFAULT_MAX_FRAMES,
        )
        .map_err(|error| TunnelSessionError::SecureRejected(error.code))?;
        let body =
            serde_json::to_string(&server_hello).map_err(|_| TunnelSessionError::InvalidTunnel)?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| TunnelSessionError::Storage)?;
        // A fresh hello is an explicit epoch replacement. It also drops the
        // authenticated secure-device mapping for the old epoch immediately.
        sessions.insert(
            envelope.client_id.clone(),
            ClientSession::Pending(PendingSession {
                epoch: envelope.epoch.clone(),
                pending,
            }),
        );
        Ok(Some(desktop_tunnel(
            DesktopTunnelPhase::ServerHello,
            envelope,
            body,
        )))
    }

    pub fn handle_client_auth(
        &self,
        envelope: &ForwardedClientTunnelEnvelope,
    ) -> Result<Option<DesktopTunnelEnvelope>, TunnelSessionError> {
        if envelope.phase != ClientTunnelPhase::ClientAuth {
            return Err(TunnelSessionError::InvalidTunnel);
        }
        // Keep this guard scoped strictly to removing/validating the pending
        // session. Credential verification runs below and authenticated state is
        // then installed with a second sessions.lock(); retaining this guard
        // across that point self-deadlocks the same thread.
        let pending = {
            let mut sessions = self
                .sessions
                .lock()
                .map_err(|_| TunnelSessionError::Storage)?;
            let Some(state) = sessions.remove(&envelope.client_id) else {
                return Ok(None);
            };
            if state.epoch() != envelope.epoch {
                sessions.insert(envelope.client_id.clone(), state);
                return Ok(None);
            }
            match state {
                ClientSession::Pending(pending) => pending.pending,
                ClientSession::Authenticated(state) => {
                    sessions.insert(
                        envelope.client_id.clone(),
                        ClientSession::Authenticated(state),
                    );
                    return Err(TunnelSessionError::InvalidTunnel);
                }
            }
        };

        let registry = self.registry.clone();
        let complete = pending
            .finish(envelope.body.as_bytes(), |request| match request.mode {
                ClientAuthMode::Pair => registry
                    .activate_pairing(
                        &request.device_id,
                        &request.credential,
                        &request.client_name,
                        &request.platform,
                        "relay",
                    )
                    .map(|activation| {
                        activation.map(|activation| CredentialVerification {
                            resume_credential: Some(activation.resume_credential),
                        })
                    }),
                ClientAuthMode::Resume => registry
                    .authenticate_resume(
                        &request.device_id,
                        &request.credential,
                        &request.client_name,
                        &request.platform,
                        "relay",
                    )
                    .map(|device| {
                        device.map(|_| CredentialVerification {
                            resume_credential: None,
                        })
                    }),
            })
            .map_err(|error| TunnelSessionError::SecureRejected(error.code))?;
        let body = String::from_utf8(complete.server_auth_frame)
            .map_err(|_| TunnelSessionError::InvalidTunnel)?;
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| TunnelSessionError::Storage)?;
        sessions.insert(
            envelope.client_id.clone(),
            ClientSession::Authenticated(AuthenticatedSession {
                epoch: envelope.epoch.clone(),
                secure_device_id: complete.device_id,
                channel: Arc::new(Mutex::new(complete.channel)),
            }),
        );
        Ok(Some(desktop_tunnel(
            DesktopTunnelPhase::ServerAuth,
            envelope,
            body,
        )))
    }

    pub fn open_request(
        &self,
        envelope: &ForwardedClientTunnelEnvelope,
    ) -> Result<Option<DecryptedTunnelRequest>, TunnelSessionError> {
        if !matches!(
            envelope.phase,
            ClientTunnelPhase::Request | ClientTunnelPhase::Stream
        ) {
            return Err(TunnelSessionError::InvalidTunnel);
        }
        let route = {
            let sessions = self
                .sessions
                .lock()
                .map_err(|_| TunnelSessionError::Storage)?;
            let Some(ClientSession::Authenticated(session)) = sessions.get(&envelope.client_id)
            else {
                return Ok(None);
            };
            if session.epoch != envelope.epoch {
                return Ok(None);
            }
            TunnelRoute {
                client_id: envelope.client_id.clone(),
                epoch: envelope.epoch.clone(),
                secure_device_id: session.secure_device_id.clone(),
                channel: session.channel.clone(),
            }
        };
        if self
            .registry
            .is_revoked(&route.secure_device_id)
            .map_err(|_| TunnelSessionError::Storage)?
        {
            self.drop_route_if_current(&route);
            return Err(TunnelSessionError::SecureRejected(
                CloseReasonCode::DeviceRevoked,
            ));
        }
        let plaintext = route
            .channel
            .lock()
            .map_err(|_| TunnelSessionError::Storage)?
            .open(envelope.body.as_bytes())
            .map_err(|error| TunnelSessionError::SecureRejected(error.code))?;
        let inner = protocol::decode(&plaintext).map_err(|_| TunnelSessionError::InvalidInner)?;
        let WireEnvelope::Request(request) = inner else {
            return Err(TunnelSessionError::InvalidInner);
        };
        if request.id != envelope.id {
            return Err(TunnelSessionError::InvalidInner);
        }
        let streaming = envelope.phase == ClientTunnelPhase::Stream;
        if streaming != (request.operation == protocol::Operation::VoiceSessionAudio) {
            return Err(TunnelSessionError::InvalidInner);
        }
        Ok(Some(DecryptedTunnelRequest {
            request,
            route,
            streaming,
        }))
    }

    pub fn seal_response(
        &self,
        route: &TunnelRoute,
        response: &WireEnvelope,
    ) -> Result<Option<DesktopTunnelEnvelope>, TunnelSessionError> {
        if !self.route_is_current(route)? {
            return Ok(None);
        }
        let wire = encode_response_with_limit(response)?;
        let frame = route
            .channel
            .lock()
            .map_err(|_| TunnelSessionError::Storage)?
            .seal(&wire)
            .map_err(|error| TunnelSessionError::SecureRejected(error.code))?;
        let body = String::from_utf8(frame).map_err(|_| TunnelSessionError::InvalidTunnel)?;
        Ok(Some(DesktopTunnelEnvelope {
            version: TUNNEL_PROTOCOL_VERSION,
            kind: "tunnel".to_string(),
            phase: DesktopTunnelPhase::Response,
            id: wire_envelope_id(response).to_string(),
            epoch: route.epoch.clone(),
            body,
            client_id: route.client_id.clone(),
        }))
    }

    pub fn seal_event(&self, event: &WireEnvelope) -> Vec<DesktopTunnelEnvelope> {
        let WireEnvelope::Event(event_envelope) = event else {
            return Vec::new();
        };
        let Ok(plaintext) = serde_json::to_vec(event) else {
            return Vec::new();
        };
        if plaintext.len() > protocol::MAX_MESSAGE_BYTES {
            return Vec::new();
        }
        let routes = self.authenticated_routes();
        routes
            .into_iter()
            .filter_map(|route| {
                if !self.route_is_current(&route).ok()? {
                    return None;
                }
                let frame = route.channel.lock().ok()?.seal(&plaintext).ok()?;
                let body = String::from_utf8(frame).ok()?;
                Some(DesktopTunnelEnvelope {
                    version: TUNNEL_PROTOCOL_VERSION,
                    kind: "tunnel".to_string(),
                    phase: DesktopTunnelPhase::Event,
                    id: event_envelope.id.clone(),
                    epoch: route.epoch,
                    body,
                    client_id: route.client_id,
                })
            })
            .collect()
    }

    pub fn terminate_secure_device(&self, secure_device_id: &str) -> Vec<String> {
        let Ok(mut sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        let mut clients = Vec::new();
        sessions.retain(|client_id, state| {
            let matches = matches!(
                state,
                ClientSession::Authenticated(session)
                    if session.secure_device_id == secure_device_id
            );
            if matches {
                clients.push(client_id.clone());
            }
            !matches
        });
        clients
    }

    pub fn mapped_client_ids(&self, secure_device_id: &str) -> Vec<String> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        sessions
            .iter()
            .filter_map(|(client_id, state)| match state {
                ClientSession::Authenticated(session)
                    if session.secure_device_id == secure_device_id =>
                {
                    Some(client_id.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn authenticated_routes(&self) -> Vec<TunnelRoute> {
        let Ok(sessions) = self.sessions.lock() else {
            return Vec::new();
        };
        sessions
            .iter()
            .filter_map(|(client_id, state)| match state {
                ClientSession::Authenticated(session) => Some(TunnelRoute {
                    client_id: client_id.clone(),
                    epoch: session.epoch.clone(),
                    secure_device_id: session.secure_device_id.clone(),
                    channel: session.channel.clone(),
                }),
                ClientSession::Pending(_) => None,
            })
            .collect()
    }

    fn route_is_current(&self, route: &TunnelRoute) -> Result<bool, TunnelSessionError> {
        let sessions = self
            .sessions
            .lock()
            .map_err(|_| TunnelSessionError::Storage)?;
        let current = matches!(
            sessions.get(&route.client_id),
            Some(ClientSession::Authenticated(session))
                if session.epoch == route.epoch
                    && session.secure_device_id == route.secure_device_id
                    && Arc::ptr_eq(&session.channel, &route.channel)
        );
        if !current {
            return Ok(false);
        }
        // Revocation is persisted before the supervisor tears down its live
        // mappings. Re-check the registry at the sealing boundary so an
        // already-admitted request or queued event cannot reach a device in
        // that small teardown window.
        Ok(!self
            .registry
            .is_revoked(&route.secure_device_id)
            .map_err(|_| TunnelSessionError::Storage)?)
    }

    fn drop_route_if_current(&self, route: &TunnelRoute) {
        let Ok(mut sessions) = self.sessions.lock() else {
            return;
        };
        let current = matches!(
            sessions.get(&route.client_id),
            Some(ClientSession::Authenticated(session))
                if session.epoch == route.epoch && Arc::ptr_eq(&session.channel, &route.channel)
        );
        if current {
            sessions.remove(&route.client_id);
        }
    }
}

fn desktop_tunnel(
    phase: DesktopTunnelPhase,
    source: &ForwardedClientTunnelEnvelope,
    body: String,
) -> DesktopTunnelEnvelope {
    DesktopTunnelEnvelope {
        version: TUNNEL_PROTOCOL_VERSION,
        kind: "tunnel".to_string(),
        phase,
        id: source.id.clone(),
        epoch: source.epoch.clone(),
        body,
        client_id: source.client_id.clone(),
    }
}

fn wire_envelope_id(envelope: &WireEnvelope) -> &str {
    match envelope {
        WireEnvelope::Request(value) => &value.id,
        WireEnvelope::Response(value) => &value.id,
        WireEnvelope::Error(value) => &value.id,
        WireEnvelope::Event(value) => &value.id,
    }
}

fn encode_response_with_limit(response: &WireEnvelope) -> Result<Vec<u8>, TunnelSessionError> {
    let encoded = serde_json::to_vec(response).map_err(|_| TunnelSessionError::InvalidInner)?;
    if encoded.len() <= protocol::MAX_MESSAGE_BYTES {
        return Ok(encoded);
    }
    let (id, operation) = match response {
        WireEnvelope::Response(value) => (&value.id, Some(value.operation)),
        WireEnvelope::Error(value) => (&value.id, value.operation),
        _ => return Err(TunnelSessionError::InvalidInner),
    };
    let fallback = WireEnvelope::Error(ErrorEnvelope {
        version: protocol::PROTOCOL_VERSION,
        id: id.clone(),
        operation,
        error: RemoteError::MessageTooLarge,
    });
    serde_json::to_vec(&fallback).map_err(|_| TunnelSessionError::InvalidInner)
}

#[cfg(test)]
mod tests {
    use super::super::secure_channel::test_support::TestClientChannel;
    use super::*;
    use serde_json::json;
    use std::path::{Path, PathBuf};
    use uuid::Uuid;

    fn temp_root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("proofstack-relay-v2-{name}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn forwarded(
        phase: ClientTunnelPhase,
        id: impl Into<String>,
        epoch: &str,
        client_id: &str,
        body: String,
    ) -> ForwardedClientTunnelEnvelope {
        ForwardedClientTunnelEnvelope {
            version: 2,
            kind: "tunnel".into(),
            phase,
            id: id.into(),
            epoch: epoch.into(),
            body,
            client_id: client_id.into(),
        }
    }

    fn make_manager(root: &Path) -> (RelayTunnelV2, Arc<DesktopIdentity>, Arc<DeviceRegistry>) {
        // Keep unit tests independent of the host Keychain. Production receives
        // the supervisor-owned persisted identity Arc via bind_secure_resources.
        let identity = Arc::new(DesktopIdentity::from_secret([7; 32]).unwrap());
        let registry = Arc::new(DeviceRegistry::load(root).unwrap());
        (
            RelayTunnelV2::new(identity.clone(), registry.clone()),
            identity,
            registry,
        )
    }

    fn establish_pair(
        manager: &RelayTunnelV2,
        identity: &DesktopIdentity,
        registry: &DeviceRegistry,
        client_id: &str,
        epoch: &str,
    ) -> (TestClientChannel, String, String) {
        let seed = registry.issue_pairing_device("iPhone", Vec::new()).unwrap();
        let mut client = TestClientChannel::new(1, 1);
        let hello_id = Uuid::new_v4().to_string();
        let server_hello = manager
            .handle_client_hello(&forwarded(
                ClientTunnelPhase::ClientHello,
                hello_id,
                epoch,
                client_id,
                String::from_utf8(client.hello_bytes()).unwrap(),
            ))
            .unwrap()
            .unwrap();
        let auth = client.accept_server_hello_and_build_auth(
            server_hello.body.as_bytes(),
            identity.public_key(),
            ClientAuthMode::Pair,
            &seed.device.device_id,
            &seed.pairing_credential,
            "iPhone",
            "ios",
        );
        let auth_id = Uuid::new_v4().to_string();
        let server_auth = manager
            .handle_client_auth(&forwarded(
                ClientTunnelPhase::ClientAuth,
                auth_id,
                epoch,
                client_id,
                String::from_utf8(auth).unwrap(),
            ))
            .unwrap()
            .unwrap();
        let outer = encode_desktop_tunnel(&server_auth).unwrap();
        assert!(!outer.contains(&seed.pairing_credential));
        let (secure_device_id, resume) =
            client.accept_server_authenticated(server_auth.body.as_bytes());
        let resume = resume.unwrap();
        assert!(!outer.contains(&resume));
        (client, secure_device_id, resume)
    }

    fn establish_resume(
        manager: &RelayTunnelV2,
        identity: &DesktopIdentity,
        client_id: &str,
        epoch: &str,
        secure_device_id: &str,
        credential: &str,
    ) -> TestClientChannel {
        let mut client = TestClientChannel::new(1, 1);
        let hello = manager
            .handle_client_hello(&forwarded(
                ClientTunnelPhase::ClientHello,
                Uuid::new_v4().to_string(),
                epoch,
                client_id,
                String::from_utf8(client.hello_bytes()).unwrap(),
            ))
            .unwrap()
            .unwrap();
        let auth = client.accept_server_hello_and_build_auth(
            hello.body.as_bytes(),
            identity.public_key(),
            ClientAuthMode::Resume,
            secure_device_id,
            credential,
            "iPhone",
            "ios",
        );
        let server_auth = manager
            .handle_client_auth(&forwarded(
                ClientTunnelPhase::ClientAuth,
                Uuid::new_v4().to_string(),
                epoch,
                client_id,
                String::from_utf8(auth).unwrap(),
            ))
            .unwrap()
            .unwrap();
        let (authenticated_id, rotated) =
            client.accept_server_authenticated(server_auth.body.as_bytes());
        assert_eq!(authenticated_id, secure_device_id);
        assert!(rotated.is_none());
        client
    }

    #[test]
    fn strict_v2_schema_rejects_unknown_fields_and_bad_client_ids() {
        let valid = json!({
            "version": 2,
            "kind": "tunnel",
            "phase": "client_hello",
            "id": "id",
            "epoch": "epoch",
            "body": "{}",
            "clientId": "client_abc"
        });
        assert!(matches!(
            decode_if_v2(serde_json::to_string(&valid).unwrap().as_bytes()),
            Ok(Some(InboundTunnelMessage::Tunnel(_)))
        ));
        let mut unknown = valid.clone();
        unknown
            .as_object_mut()
            .unwrap()
            .insert("operation".into(), json!("projects.list"));
        assert_eq!(
            decode_if_v2(serde_json::to_string(&unknown).unwrap().as_bytes()),
            Err(TunnelDecodeError::InvalidTunnel)
        );
        let mut spoofed = valid;
        spoofed
            .as_object_mut()
            .unwrap()
            .insert("clientId".into(), json!("secure-device"));
        assert_eq!(
            decode_if_v2(serde_json::to_string(&spoofed).unwrap().as_bytes()),
            Err(TunnelDecodeError::InvalidTunnel)
        );
    }

    #[test]
    fn pairing_rotates_bootstrap_to_encrypted_durable_resume_and_resume_works() {
        let root = temp_root("pair-resume");
        let (manager, identity, registry) = make_manager(&root);
        let (_client, secure_device_id, resume) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch-a");
        assert!(!resume.is_empty());
        assert_eq!(
            manager.mapped_client_ids(&secure_device_id),
            vec!["client_a"]
        );
        let _resumed = establish_resume(
            &manager,
            &identity,
            "client_a",
            "epoch-b",
            &secure_device_id,
            &resume,
        );
        assert_eq!(
            manager.mapped_client_ids(&secure_device_id),
            vec!["client_a"]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fresh_epoch_replaces_old_and_old_epoch_request_is_dropped() {
        let root = temp_root("epoch");
        let (manager, identity, registry) = make_manager(&root);
        let (mut client, _device, _resume) =
            establish_pair(&manager, &identity, &registry, "client_a", "old");
        let request = RequestEnvelope::new(protocol::Operation::ProjectsList, json!({})).unwrap();
        let frame = client
            .seal_payload(&serde_json::to_vec(&WireEnvelope::Request(request.clone())).unwrap());
        let mut new_client = TestClientChannel::new(1, 1);
        manager
            .handle_client_hello(&forwarded(
                ClientTunnelPhase::ClientHello,
                Uuid::new_v4().to_string(),
                "new",
                "client_a",
                String::from_utf8(new_client.hello_bytes()).unwrap(),
            ))
            .unwrap();
        assert!(manager
            .open_request(&forwarded(
                ClientTunnelPhase::Request,
                request.id,
                "old",
                "client_a",
                String::from_utf8(frame).unwrap(),
            ))
            .unwrap()
            .is_none());
        let _ = &mut new_client;
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn outer_request_id_must_match_encrypted_inner_request_id() {
        let root = temp_root("id");
        let (manager, identity, registry) = make_manager(&root);
        let (mut client, _device, _resume) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch");
        let request = RequestEnvelope::new(protocol::Operation::ProjectsList, json!({})).unwrap();
        let frame =
            client.seal_payload(&serde_json::to_vec(&WireEnvelope::Request(request)).unwrap());
        assert!(matches!(
            manager.open_request(&forwarded(
                ClientTunnelPhase::Request,
                Uuid::new_v4().to_string(),
                "epoch",
                "client_a",
                String::from_utf8(frame).unwrap(),
            )),
            Err(TunnelSessionError::InvalidInner)
        ));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn application_request_and_response_are_opaque_to_relay() {
        let root = temp_root("opacity");
        let (manager, identity, registry) = make_manager(&root);
        let (mut client, _device, _resume) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch");
        let request = RequestEnvelope::new(
            protocol::Operation::ProjectsList,
            json!({ "private": "request-secret" }),
        )
        .unwrap();
        let request_frame = client
            .seal_payload(&serde_json::to_vec(&WireEnvelope::Request(request.clone())).unwrap());
        let outer_request = forwarded(
            ClientTunnelPhase::Request,
            request.id.clone(),
            "epoch",
            "client_a",
            String::from_utf8(request_frame).unwrap(),
        );
        let encoded_outer = serde_json::to_string(&outer_request).unwrap();
        assert!(!encoded_outer.contains("projects.list"));
        assert!(!encoded_outer.contains("request-secret"));
        let decrypted = manager.open_request(&outer_request).unwrap().unwrap();
        let response =
            protocol::response(&decrypted.request, json!({ "private": "response-secret" }))
                .unwrap();
        let encrypted = manager
            .seal_response(&decrypted.route, &response)
            .unwrap()
            .unwrap();
        let encoded_response = encode_desktop_tunnel(&encrypted).unwrap();
        assert!(!encoded_response.contains("projects.list"));
        assert!(!encoded_response.contains("response-secret"));
        assert_eq!(
            client.open_payload(encrypted.body.as_bytes()),
            serde_json::to_vec(&response).unwrap()
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn targeted_events_are_encrypted_independently_and_opaque_to_relay() {
        let root = temp_root("events");
        let (manager, identity, registry) = make_manager(&root);
        let (mut first, _, _) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch-a");
        let (mut second, _, _) =
            establish_pair(&manager, &identity, &registry, "client_b", "epoch-b");
        let event = WireEnvelope::Event(protocol::EventEnvelope {
            version: protocol::PROTOCOL_VERSION,
            id: "evt-secret".into(),
            sequence: None,
            event_type: "assistant-message".into(),
            project_id: None,
            session_id: None,
            conversation_id: None,
            payload: json!({ "content": "relay-must-not-see-this" }),
        });
        let plaintext = serde_json::to_vec(&event).unwrap();
        let frames = manager.seal_event(&event);
        assert_eq!(frames.len(), 2);
        for frame in &frames {
            let outer = encode_desktop_tunnel(frame).unwrap();
            assert!(!outer.contains("assistant-message"));
            assert!(!outer.contains("relay-must-not-see-this"));
        }
        let first_frame = frames
            .iter()
            .find(|frame| frame.client_id == "client_a")
            .unwrap();
        let second_frame = frames
            .iter()
            .find(|frame| frame.client_id == "client_b")
            .unwrap();
        assert_eq!(first.open_payload(first_frame.body.as_bytes()), plaintext);
        assert_eq!(second.open_payload(second_frame.body.as_bytes()), plaintext);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn revoked_resume_is_rejected() {
        let root = temp_root("revoke");
        let (manager, identity, registry) = make_manager(&root);
        let (_client, secure_device_id, resume) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch-a");
        registry.revoke(&secure_device_id).unwrap();
        let mut client = TestClientChannel::new(1, 1);
        let hello = manager
            .handle_client_hello(&forwarded(
                ClientTunnelPhase::ClientHello,
                Uuid::new_v4().to_string(),
                "epoch-b",
                "client_a",
                String::from_utf8(client.hello_bytes()).unwrap(),
            ))
            .unwrap()
            .unwrap();
        let auth = client.accept_server_hello_and_build_auth(
            hello.body.as_bytes(),
            identity.public_key(),
            ClientAuthMode::Resume,
            &secure_device_id,
            &resume,
            "iPhone",
            "ios",
        );
        assert_eq!(
            manager.handle_client_auth(&forwarded(
                ClientTunnelPhase::ClientAuth,
                Uuid::new_v4().to_string(),
                "epoch-b",
                "client_a",
                String::from_utf8(auth).unwrap(),
            )),
            Err(TunnelSessionError::SecureRejected(
                CloseReasonCode::Unauthorized
            ))
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn revocation_blocks_already_admitted_responses_and_events() {
        let root = temp_root("revoke-sealing");
        let (manager, identity, registry) = make_manager(&root);
        let (mut client, secure_device_id, _) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch-a");
        let request = RequestEnvelope::new(protocol::Operation::ProjectsList, json!({})).unwrap();
        let frame = client
            .seal_payload(&serde_json::to_vec(&WireEnvelope::Request(request.clone())).unwrap());
        let admitted = manager
            .open_request(&forwarded(
                ClientTunnelPhase::Request,
                request.id.clone(),
                "epoch-a",
                "client_a",
                String::from_utf8(frame).unwrap(),
            ))
            .unwrap()
            .unwrap();

        registry.revoke(&secure_device_id).unwrap();

        let response = protocol::response(&request, json!({ "ok": true })).unwrap();
        assert!(manager
            .seal_response(&admitted.route, &response)
            .unwrap()
            .is_none());

        let event = WireEnvelope::Event(protocol::EventEnvelope {
            version: protocol::PROTOCOL_VERSION,
            id: "evt-after-revoke".into(),
            sequence: None,
            event_type: "assistant-message".into(),
            project_id: None,
            session_id: None,
            conversation_id: None,
            payload: json!({ "content": "must-not-seal" }),
        });
        assert!(manager.seal_event(&event).is_empty());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn inner_protocol_keeps_exact_256_kib_boundary_inside_larger_tunnel() {
        let root = temp_root("boundary");
        let (manager, identity, registry) = make_manager(&root);
        let (mut client, _, _) =
            establish_pair(&manager, &identity, &registry, "client_a", "epoch");
        let id = Uuid::new_v4().to_string();
        let base = RequestEnvelope {
            version: protocol::PROTOCOL_VERSION,
            id: id.clone(),
            operation: protocol::Operation::ProjectsList,
            payload: json!({ "blob": "" }),
        };
        let base_len = serde_json::to_vec(&WireEnvelope::Request(base.clone()))
            .unwrap()
            .len();
        let fill = protocol::MAX_MESSAGE_BYTES - base_len;
        let exact = RequestEnvelope {
            payload: json!({ "blob": "x".repeat(fill) }),
            ..base.clone()
        };
        let exact_bytes = serde_json::to_vec(&WireEnvelope::Request(exact.clone())).unwrap();
        assert_eq!(exact_bytes.len(), protocol::MAX_MESSAGE_BYTES);
        let exact_frame = client.seal_payload(&exact_bytes);
        let outer = forwarded(
            ClientTunnelPhase::Request,
            id.clone(),
            "epoch",
            "client_a",
            String::from_utf8(exact_frame).unwrap(),
        );
        assert!(manager.open_request(&outer).unwrap().is_some());

        let too_large = RequestEnvelope {
            payload: json!({ "blob": "x".repeat(fill + 1) }),
            ..base
        };
        let too_large_bytes = serde_json::to_vec(&WireEnvelope::Request(too_large)).unwrap();
        assert_eq!(too_large_bytes.len(), protocol::MAX_MESSAGE_BYTES + 1);
        let too_large_frame = client.seal_payload(&too_large_bytes);
        assert!(matches!(
            manager.open_request(&forwarded(
                ClientTunnelPhase::Request,
                id,
                "epoch",
                "client_a",
                String::from_utf8(too_large_frame).unwrap(),
            )),
            Err(TunnelSessionError::InvalidInner)
        ));
        let _ = std::fs::remove_dir_all(root);
    }
}
