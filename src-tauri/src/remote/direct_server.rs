//! Direct LAN WebSocket server for paired mobile clients.
//!
//! The listener itself knows nothing about FlagForge AI request routing. After a
//! client completes the secure-channel handshake, decrypted payload bytes are
//! handed to the injected callback and any callback response is re-encrypted.

use super::device_registry::DeviceRegistry;
use super::diagnostics::{DiagnosticCode, DirectDiagnostics};
use super::identity::DesktopIdentity;
use super::secure_channel::{
    ClientAuthMode, CloseReasonCode, CredentialVerification, ProtocolCompatibility,
    ServerHandshake, DEFAULT_MAX_FRAMES, MAX_HANDSHAKE_MESSAGE_BYTES,
};
use futures_util::{SinkExt, StreamExt};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use tokio::time::{timeout, Instant};
use tokio_tungstenite::{
    accept_async_with_config,
    tungstenite::protocol::{frame::coding::CloseCode, CloseFrame, Message, WebSocketConfig},
    WebSocketStream,
};
use uuid::Uuid;

pub const DEFAULT_DIRECT_PORT: u16 = 6768;
pub const DEFAULT_MAX_CONNECTIONS: usize = 64;
pub const DEFAULT_MAX_MESSAGE_BYTES: usize = super::protocol::MAX_MESSAGE_BYTES;
pub const DEFAULT_PRE_AUTH_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);
pub const DEFAULT_LIVENESS_TIMEOUT: Duration = Duration::from_secs(45);
/// Kept in lockstep with the mobile pairing parser so a desktop with many
/// virtual/private interfaces never emits a QR the phone must reject.
pub const MAX_ADVERTISED_ENDPOINTS: usize = 8;

pub type DirectPayloadFuture =
    Pin<Box<dyn Future<Output = Result<Option<Vec<u8>>, String>> + Send + 'static>>;
pub type DirectPayloadCallback =
    Arc<dyn Fn(AuthenticatedPeer, Vec<u8>) -> DirectPayloadFuture + Send + Sync + 'static>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedPeer {
    pub device_id: String,
    pub remote_addr: SocketAddr,
}

#[derive(Debug, Clone)]
pub struct DirectServerConfig {
    pub port: u16,
    pub bind_lan: bool,
    pub max_connections: usize,
    pub max_message_bytes: usize,
    pub max_frames: u64,
    pub pre_auth_timeout: Duration,
    pub heartbeat_interval: Duration,
    pub liveness_timeout: Duration,
    pub compatibility: ProtocolCompatibility,
}

impl Default for DirectServerConfig {
    fn default() -> Self {
        Self {
            port: DEFAULT_DIRECT_PORT,
            bind_lan: false,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            max_frames: DEFAULT_MAX_FRAMES,
            pre_auth_timeout: DEFAULT_PRE_AUTH_TIMEOUT,
            heartbeat_interval: DEFAULT_HEARTBEAT_INTERVAL,
            liveness_timeout: DEFAULT_LIVENESS_TIMEOUT,
            compatibility: ProtocolCompatibility::new(1, 1),
        }
    }
}

#[derive(Clone)]
enum ConnectionControl {
    TerminateRevoked,
    Push(Vec<u8>),
}

type ConnectionTable =
    Arc<Mutex<HashMap<String, HashMap<Uuid, mpsc::UnboundedSender<ConnectionControl>>>>>;

pub struct DirectServerHandle {
    local_addr: SocketAddr,
    bind_lan: bool,
    shutdown: watch::Sender<bool>,
    task: JoinHandle<()>,
    connections: ConnectionTable,
    max_message_bytes: usize,
}

impl DirectServerHandle {
    pub async fn start(
        config: DirectServerConfig,
        identity: Arc<DesktopIdentity>,
        registry: Arc<DeviceRegistry>,
        callback: DirectPayloadCallback,
        diagnostics: Arc<DirectDiagnostics>,
    ) -> io::Result<Self> {
        let listener = bind_direct_listener(&config).await?;
        let local_addr = listener.local_addr()?;
        let (shutdown, shutdown_rx) = watch::channel(false);
        let connections = Arc::new(Mutex::new(HashMap::new()));
        let task_connections = connections.clone();
        let task_diagnostics = diagnostics.clone();
        let task = tokio::spawn(run_listener(
            listener,
            config.clone(),
            identity,
            registry,
            callback,
            diagnostics,
            task_connections,
            shutdown_rx,
        ));
        task_diagnostics.record(
            DiagnosticCode::ListenerStarted,
            None,
            Some(local_addr),
            Some(if config.bind_lan { "lan" } else { "loopback" }),
        );
        Ok(Self {
            local_addr,
            bind_lan: config.bind_lan,
            shutdown,
            task,
            connections,
            max_message_bytes: config.max_message_bytes,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn connection_count(&self) -> usize {
        self.connections
            .lock()
            .map(|table| table.values().map(HashMap::len).sum())
            .unwrap_or_default()
    }

    pub fn connected_device_ids(&self) -> Vec<String> {
        let Ok(table) = self.connections.lock() else {
            return Vec::new();
        };
        let mut device_ids = table
            .iter()
            .filter(|(_, connections)| !connections.is_empty())
            .map(|(device_id, _)| device_id.clone())
            .collect::<Vec<_>>();
        device_ids.sort();
        device_ids
    }

    pub fn terminate_device(&self, device_id: &str) -> usize {
        let Ok(mut table) = self.connections.lock() else {
            return 0;
        };
        let Some(senders) = table.get_mut(device_id) else {
            return 0;
        };
        let mut terminated = 0;
        senders.retain(|_, sender| {
            let sent = sender.send(ConnectionControl::TerminateRevoked).is_ok();
            if sent {
                terminated += 1;
            }
            sent
        });
        if senders.is_empty() {
            table.remove(device_id);
        }
        terminated
    }

    pub fn send_to_device(
        &self,
        device_id: &str,
        plaintext: &[u8],
    ) -> Result<usize, DirectSendError> {
        self.validate_push_size(plaintext)?;
        let Ok(mut table) = self.connections.lock() else {
            return Err(DirectSendError::Unavailable);
        };
        let Some(senders) = table.get_mut(device_id) else {
            return Ok(0);
        };
        let mut delivered = 0;
        senders.retain(|_, sender| {
            let sent = sender
                .send(ConnectionControl::Push(plaintext.to_vec()))
                .is_ok();
            if sent {
                delivered += 1;
            }
            sent
        });
        if senders.is_empty() {
            table.remove(device_id);
        }
        Ok(delivered)
    }

    pub fn broadcast(&self, plaintext: &[u8]) -> Result<usize, DirectSendError> {
        self.validate_push_size(plaintext)?;
        let Ok(mut table) = self.connections.lock() else {
            return Err(DirectSendError::Unavailable);
        };
        let mut delivered = 0;
        table.retain(|_, senders| {
            senders.retain(|_, sender| {
                let sent = sender
                    .send(ConnectionControl::Push(plaintext.to_vec()))
                    .is_ok();
                if sent {
                    delivered += 1;
                }
                sent
            });
            !senders.is_empty()
        });
        Ok(delivered)
    }

    pub fn advertised_endpoints(&self) -> io::Result<Vec<String>> {
        if !self.bind_lan {
            return Ok(Vec::new());
        }
        let port = self.local_addr.port();
        let listener_is_dual_stack = self.local_addr.is_ipv6();
        let mut endpoints = advertisable_addresses()?
            .into_iter()
            .filter(|ip| listener_is_dual_stack || ip.is_ipv4())
            .map(|ip| match ip {
                IpAddr::V4(ip) => format!("ws://{ip}:{port}"),
                IpAddr::V6(ip) => format!("ws://[{ip}]:{port}"),
            })
            .collect::<Vec<_>>();
        endpoints.sort();
        endpoints.truncate(MAX_ADVERTISED_ENDPOINTS);
        Ok(endpoints)
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown.send(true);
        let _ = self.task.await;
    }

    fn validate_push_size(&self, plaintext: &[u8]) -> Result<(), DirectSendError> {
        if plaintext.len() > self.max_message_bytes {
            Err(DirectSendError::MessageTooLarge {
                size: plaintext.len(),
                max: self.max_message_bytes,
            })
        } else {
            Ok(())
        }
    }
}

async fn bind_direct_listener(config: &DirectServerConfig) -> io::Result<TcpListener> {
    if !config.bind_lan {
        return TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, config.port))).await;
    }

    // Prefer one dual-stack wildcard socket so every address we advertise is
    // actually reachable on the same port. Some platforms default IPV6_V6ONLY
    // differently, so set it explicitly rather than relying on OS defaults.
    if let Ok(socket) = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP)) {
        if socket.set_only_v6(false).is_ok() {
            let address = SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), config.port);
            if socket.bind(&address.into()).is_ok() {
                socket.set_nonblocking(true)?;
                if socket.listen(config.max_connections.max(16) as i32).is_ok() {
                    let std_listener: std::net::TcpListener = socket.into();
                    return TcpListener::from_std(std_listener);
                }
            }
        }
    }

    TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, config.port))).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectSendError {
    MessageTooLarge { size: usize, max: usize },
    Unavailable,
}

impl std::fmt::Display for DirectSendError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MessageTooLarge { size, max } => {
                write!(
                    formatter,
                    "direct payload is {size} bytes; maximum is {max}"
                )
            }
            Self::Unavailable => formatter.write_str("direct connection table is unavailable"),
        }
    }
}

impl std::error::Error for DirectSendError {}

async fn run_listener(
    listener: TcpListener,
    config: DirectServerConfig,
    identity: Arc<DesktopIdentity>,
    registry: Arc<DeviceRegistry>,
    callback: DirectPayloadCallback,
    diagnostics: Arc<DirectDiagnostics>,
    connections: ConnectionTable,
    mut shutdown: watch::Receiver<bool>,
) {
    let permits = Arc::new(Semaphore::new(config.max_connections.max(1)));
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let Ok((stream, remote_addr)) = accepted else {
                    continue;
                };
                diagnostics.record(DiagnosticCode::ConnectionOpened, None, Some(remote_addr), None);
                match permits.clone().try_acquire_owned() {
                    Ok(permit) => {
                        tokio::spawn(handle_connection(
                            stream,
                            remote_addr,
                            config.clone(),
                            identity.clone(),
                            registry.clone(),
                            callback.clone(),
                            diagnostics.clone(),
                            connections.clone(),
                            permit,
                            shutdown.clone(),
                        ));
                    }
                    Err(_) => {
                        diagnostics.record(DiagnosticCode::ServerBusy, None, Some(remote_addr), None);
                        tokio::spawn(reject_busy(stream));
                    }
                }
            }
        }
    }
    diagnostics.record(DiagnosticCode::ListenerStopped, None, None, None);
}

#[allow(clippy::too_many_arguments)]
async fn handle_connection(
    stream: TcpStream,
    remote_addr: SocketAddr,
    config: DirectServerConfig,
    identity: Arc<DesktopIdentity>,
    registry: Arc<DeviceRegistry>,
    callback: DirectPayloadCallback,
    diagnostics: Arc<DirectDiagnostics>,
    connections: ConnectionTable,
    _permit: OwnedSemaphorePermit,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut websocket_config = WebSocketConfig::default();
    let encrypted_wire_limit = config
        .max_message_bytes
        .saturating_mul(2)
        .saturating_add(4096);
    websocket_config.max_message_size = Some(encrypted_wire_limit);
    websocket_config.max_frame_size = Some(encrypted_wire_limit);
    let mut socket = tokio::select! {
        changed = shutdown.changed() => {
            let _ = changed;
            return;
        }
        accepted = accept_async_with_config(stream, Some(websocket_config)) => {
            let Ok(socket) = accepted else {
                diagnostics.record(
                    DiagnosticCode::ConnectionClosed,
                    None,
                    Some(remote_addr),
                    Some("websocket_handshake_failed"),
                );
                return;
            };
            socket
        }
    };
    diagnostics.record(
        DiagnosticCode::HandshakeStarted,
        None,
        Some(remote_addr),
        None,
    );
    let handshake = tokio::select! {
        changed = shutdown.changed() => {
            let _ = changed;
            let _ = socket.close(None).await;
            return;
        }
        handshake = timeout(
            config.pre_auth_timeout,
            authenticate_socket(
                &mut socket,
                remote_addr,
                &config,
                &identity,
                &registry,
                &diagnostics,
            ),
        ) => handshake,
    };
    let complete = match handshake {
        Err(_) => {
            diagnostics.record(
                DiagnosticCode::PreAuthTimeout,
                None,
                Some(remote_addr),
                None,
            );
            close_with_reason(&mut socket, CloseReasonCode::PreAuthTimeout).await;
            return;
        }
        Ok(Err(error)) => {
            record_secure_error(&diagnostics, remote_addr, &error);
            close_with_reason(&mut socket, error.code).await;
            return;
        }
        Ok(Ok(result)) => result,
    };

    let peer = AuthenticatedPeer {
        device_id: complete.device_id.clone(),
        remote_addr,
    };
    let connection_id = Uuid::new_v4();
    let (control_tx, mut control_rx) = mpsc::unbounded_channel();
    register_connection(&connections, &peer.device_id, connection_id, control_tx);
    let _registration = ConnectionRegistration {
        table: connections,
        device_id: peer.device_id.clone(),
        connection_id,
    };
    let auth_text = match String::from_utf8(complete.server_auth_frame.clone()) {
        Ok(value) => value,
        Err(_) => {
            close_with_reason(&mut socket, CloseReasonCode::Internal).await;
            return;
        }
    };
    if socket.send(Message::Text(auth_text.into())).await.is_err() {
        return;
    }
    diagnostics.record(
        DiagnosticCode::Authenticated,
        Some(&peer.device_id),
        Some(remote_addr),
        None,
    );
    let mut channel = complete.channel;
    let mut heartbeat =
        tokio::time::interval(config.heartbeat_interval.max(Duration::from_millis(250)));
    heartbeat.tick().await;
    let mut last_activity = Instant::now();

    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                let _ = changed;
                let _ = socket.close(None).await;
                break;
            }
            control = control_rx.recv() => {
                match control {
                    Some(ConnectionControl::TerminateRevoked) => {
                        diagnostics.record(DiagnosticCode::DeviceRevoked, Some(&peer.device_id), Some(remote_addr), None);
                        close_with_reason(&mut socket, CloseReasonCode::DeviceRevoked).await;
                        break;
                    }
                    Some(ConnectionControl::Push(plaintext)) => {
                        let frame = match channel.seal(&plaintext) {
                            Ok(frame) => frame,
                            Err(error) => {
                                close_with_reason(&mut socket, error.code).await;
                                break;
                            }
                        };
                        if socket.send(Message::Binary(frame.into())).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
            _ = heartbeat.tick() => {
                if last_activity.elapsed() > config.liveness_timeout {
                    diagnostics.record(DiagnosticCode::HeartbeatTimeout, Some(&peer.device_id), Some(remote_addr), None);
                    close_with_reason(&mut socket, CloseReasonCode::LivenessTimeout).await;
                    break;
                }
                if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            message = socket.next() => {
                let Some(message) = message else {
                    break;
                };
                let Ok(message) = message else {
                    break;
                };
                match message {
                    Message::Ping(payload) => {
                        last_activity = Instant::now();
                        if socket.send(Message::Pong(payload)).await.is_err() {
                            break;
                        }
                    }
                    Message::Pong(_) => {
                        last_activity = Instant::now();
                    }
                    Message::Text(text) => {
                        last_activity = Instant::now();
                        if !handle_authenticated_payload(
                            text.as_bytes(),
                            &mut socket,
                            &mut channel,
                            &peer,
                            &registry,
                            &callback,
                            &diagnostics,
                            config.max_message_bytes,
                        ).await {
                            break;
                        }
                    }
                    Message::Binary(bytes) => {
                        last_activity = Instant::now();
                        if !handle_authenticated_payload(
                            &bytes,
                            &mut socket,
                            &mut channel,
                            &peer,
                            &registry,
                            &callback,
                            &diagnostics,
                            config.max_message_bytes,
                        ).await {
                            break;
                        }
                    }
                    Message::Close(_) => break,
                    Message::Frame(_) => {}
                }
            }
        }
    }
    diagnostics.record(
        DiagnosticCode::ConnectionClosed,
        Some(&peer.device_id),
        Some(remote_addr),
        None,
    );
}

async fn authenticate_socket(
    socket: &mut WebSocketStream<TcpStream>,
    _remote_addr: SocketAddr,
    config: &DirectServerConfig,
    identity: &DesktopIdentity,
    registry: &DeviceRegistry,
    _diagnostics: &DirectDiagnostics,
) -> Result<super::secure_channel::HandshakeComplete, super::secure_channel::SecureChannelError> {
    let client_hello = next_handshake_message(socket).await?;
    let (server_hello, pending) = match ServerHandshake::begin(
        identity,
        &client_hello,
        config.compatibility,
        config.max_frames,
    ) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let server_hello = match serde_json::to_string(&server_hello) {
        Ok(value) => value,
        Err(_) => {
            return Err(super::secure_channel::SecureChannelError::new(
                CloseReasonCode::Internal,
                "server hello encoding failed",
            ))
        }
    };
    if socket
        .send(Message::Text(server_hello.into()))
        .await
        .is_err()
    {
        return Err(super::secure_channel::SecureChannelError::new(
            CloseReasonCode::BadHandshake,
            "client disconnected during handshake",
        ));
    }
    let client_auth = next_handshake_message(socket).await?;
    let complete = match pending.finish(&client_auth, |request| match request.mode {
        ClientAuthMode::Pair => registry
            .activate_pairing(
                &request.device_id,
                &request.credential,
                &request.client_name,
                &request.platform,
                "direct",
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
                "direct",
            )
            .map(|device| {
                device.map(|_| CredentialVerification {
                    resume_credential: None,
                })
            }),
    }) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    Ok(complete)
}

async fn next_handshake_message(
    socket: &mut WebSocketStream<TcpStream>,
) -> Result<Vec<u8>, super::secure_channel::SecureChannelError> {
    loop {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                if text.len() > MAX_HANDSHAKE_MESSAGE_BYTES {
                    return Err(super::secure_channel::SecureChannelError::new(
                        CloseReasonCode::FrameTooLarge,
                        "handshake message exceeds limit",
                    ));
                }
                return Ok(text.as_bytes().to_vec());
            }
            Some(Ok(Message::Binary(bytes))) => {
                if bytes.len() > MAX_HANDSHAKE_MESSAGE_BYTES {
                    return Err(super::secure_channel::SecureChannelError::new(
                        CloseReasonCode::FrameTooLarge,
                        "handshake message exceeds limit",
                    ));
                }
                return Ok(bytes.to_vec());
            }
            Some(Ok(Message::Ping(payload))) => {
                let _ = socket.send(Message::Pong(payload)).await;
            }
            Some(Ok(Message::Pong(_))) => {}
            Some(Ok(Message::Close(_))) | None => {
                return Err(super::secure_channel::SecureChannelError::new(
                    CloseReasonCode::BadHandshake,
                    "connection closed before authentication",
                ))
            }
            Some(Ok(Message::Frame(_))) => {}
            Some(Err(_)) => {
                return Err(super::secure_channel::SecureChannelError::new(
                    CloseReasonCode::BadHandshake,
                    "websocket failed before authentication",
                ))
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_authenticated_payload(
    encoded_frame: &[u8],
    socket: &mut WebSocketStream<TcpStream>,
    channel: &mut super::secure_channel::AuthenticatedChannel,
    peer: &AuthenticatedPeer,
    registry: &DeviceRegistry,
    callback: &DirectPayloadCallback,
    diagnostics: &DirectDiagnostics,
    max_message_bytes: usize,
) -> bool {
    if registry.is_revoked(&peer.device_id).unwrap_or(true) {
        diagnostics.record(
            DiagnosticCode::DeviceRevoked,
            Some(&peer.device_id),
            Some(peer.remote_addr),
            None,
        );
        close_with_reason(socket, CloseReasonCode::DeviceRevoked).await;
        return false;
    }
    let plaintext = match channel.open(encoded_frame) {
        Ok(payload) => payload,
        Err(error) => {
            diagnostics.record(
                if error.code == CloseReasonCode::ReplayOrOutOfOrder {
                    DiagnosticCode::ReplayRejected
                } else {
                    DiagnosticCode::FrameRejected
                },
                Some(&peer.device_id),
                Some(peer.remote_addr),
                Some(error.code.reason()),
            );
            close_with_reason(socket, error.code).await;
            return false;
        }
    };
    if plaintext.len() > max_message_bytes {
        diagnostics.record(
            DiagnosticCode::FrameRejected,
            Some(&peer.device_id),
            Some(peer.remote_addr),
            Some("plaintext_too_large"),
        );
        close_with_reason(socket, CloseReasonCode::FrameTooLarge).await;
        return false;
    }
    match callback(peer.clone(), plaintext).await {
        Ok(Some(response)) if response.len() > max_message_bytes => {
            close_with_reason(socket, CloseReasonCode::FrameTooLarge).await;
            false
        }
        Ok(Some(response)) => match channel.seal(&response) {
            Ok(frame) => socket.send(Message::Binary(frame.into())).await.is_ok(),
            Err(error) => {
                close_with_reason(socket, error.code).await;
                false
            }
        },
        Ok(None) => true,
        Err(_) => {
            close_with_reason(socket, CloseReasonCode::Internal).await;
            false
        }
    }
}

async fn reject_busy(stream: TcpStream) {
    if let Ok(mut socket) = accept_async_with_config(stream, None).await {
        close_with_reason(&mut socket, CloseReasonCode::ServerBusy).await;
    }
}

async fn close_with_reason(socket: &mut WebSocketStream<TcpStream>, reason: CloseReasonCode) {
    let _ = socket
        .send(Message::Close(Some(CloseFrame {
            code: CloseCode::from(reason.websocket_code()),
            reason: reason.reason().into(),
        })))
        .await;
}

fn record_secure_error(
    diagnostics: &DirectDiagnostics,
    remote_addr: SocketAddr,
    error: &super::secure_channel::SecureChannelError,
) {
    let code = match error.code {
        CloseReasonCode::ProtocolIncompatible => DiagnosticCode::ProtocolIncompatible,
        CloseReasonCode::Unauthorized => DiagnosticCode::AuthenticationRejected,
        CloseReasonCode::ReplayOrOutOfOrder => DiagnosticCode::ReplayRejected,
        _ => DiagnosticCode::FrameRejected,
    };
    diagnostics.record(code, None, Some(remote_addr), Some(error.code.reason()));
}

fn register_connection(
    table: &ConnectionTable,
    device_id: &str,
    connection_id: Uuid,
    sender: mpsc::UnboundedSender<ConnectionControl>,
) {
    if let Ok(mut table) = table.lock() {
        table
            .entry(device_id.to_string())
            .or_default()
            .insert(connection_id, sender);
    }
}

struct ConnectionRegistration {
    table: ConnectionTable,
    device_id: String,
    connection_id: Uuid,
}

impl Drop for ConnectionRegistration {
    fn drop(&mut self) {
        let Ok(mut table) = self.table.lock() else {
            return;
        };
        let remove_device = if let Some(connections) = table.get_mut(&self.device_id) {
            connections.remove(&self.connection_id);
            connections.is_empty()
        } else {
            false
        };
        if remove_device {
            table.remove(&self.device_id);
        }
    }
}

pub fn advertisable_addresses() -> io::Result<Vec<IpAddr>> {
    let interfaces = if_addrs::get_if_addrs().map_err(io::Error::other)?;
    let mut addresses = interfaces
        .into_iter()
        .filter_map(|interface| {
            let ip = interface.ip();
            is_advertisable_interface(&interface.name, ip).then_some(ip)
        })
        .collect::<Vec<_>>();
    addresses.sort_by_key(|ip| ip.to_string());
    addresses.dedup();
    Ok(addresses)
}

pub fn is_advertisable_interface(name: &str, ip: IpAddr) -> bool {
    if is_obvious_virtual_interface(name) {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => {
            !ip.is_unspecified()
                && !ip.is_loopback()
                && !ip.is_link_local()
                && !ip.is_multicast()
                && ip != Ipv4Addr::BROADCAST
        }
        IpAddr::V6(ip) => {
            !ip.is_unspecified()
                && !ip.is_loopback()
                && !ip.is_unicast_link_local()
                && !ip.is_multicast()
        }
    }
}

fn is_obvious_virtual_interface(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase();
    [
        "utun",
        "tun",
        "tap",
        "tailscale",
        "docker",
        "veth",
        "vmnet",
        "virbr",
        "wg",
        "wireguard",
        "zerotier",
        "zt",
        "hamachi",
    ]
    .iter()
    .any(|marker| normalized.starts_with(marker) || normalized.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::secure_channel::{test_support::TestClientChannel, ClientAuthMode};
    use std::net::Ipv6Addr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio_tungstenite::connect_async;

    async fn open_and_authenticate(
        address: SocketAddr,
        desktop_public_key: [u8; 32],
        mode: ClientAuthMode,
        device_id: &str,
        credential: &str,
    ) -> (
        tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
        TestClientChannel,
        Option<String>,
    ) {
        let (mut socket, _) = connect_async(format!("ws://{address}"))
            .await
            .expect("connect direct server");
        let mut client = TestClientChannel::new(1, 1);
        socket
            .send(Message::Text(
                String::from_utf8(client.hello_bytes()).unwrap().into(),
            ))
            .await
            .unwrap();
        let server_hello = next_data_message(&mut socket).await;
        let auth = client.accept_server_hello_and_build_auth(
            &server_hello,
            desktop_public_key,
            mode,
            device_id,
            credential,
            "FlagForge AI iPhone",
            "ios",
        );
        socket
            .send(Message::Text(String::from_utf8(auth).unwrap().into()))
            .await
            .unwrap();
        let server_auth = next_data_message(&mut socket).await;
        let (authenticated_id, resume_credential) =
            client.accept_server_authenticated(&server_auth);
        assert_eq!(authenticated_id, device_id);
        (socket, client, resume_credential)
    }

    async fn next_data_message(
        socket: &mut tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<TcpStream>,
        >,
    ) -> Vec<u8> {
        loop {
            match socket.next().await.expect("socket open").expect("message") {
                Message::Text(text) => return text.as_bytes().to_vec(),
                Message::Binary(bytes) => return bytes.to_vec(),
                Message::Ping(payload) => {
                    socket.send(Message::Pong(payload)).await.unwrap();
                }
                Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(frame) => panic!("unexpected close: {frame:?}"),
            }
        }
    }

    #[test]
    fn defaults_pin_the_expected_direct_server_contract() {
        let config = DirectServerConfig::default();
        assert_eq!(config.port, 6768);
        assert_eq!(config.pre_auth_timeout, Duration::from_secs(10));
        assert!(config.max_connections >= 32);
        assert!(config.max_frames > 1);
    }

    #[test]
    fn address_filter_rejects_loopback_link_local_wildcard_and_virtual_tunnels() {
        assert!(!is_advertisable_interface(
            "en0",
            "127.0.0.1".parse().unwrap()
        ));
        assert!(!is_advertisable_interface(
            "en0",
            "0.0.0.0".parse().unwrap()
        ));
        assert!(!is_advertisable_interface(
            "en0",
            "169.254.4.5".parse().unwrap()
        ));
        assert!(!is_advertisable_interface(
            "utun4",
            "192.168.1.4".parse().unwrap()
        ));
        assert!(!is_advertisable_interface(
            "tailscale0",
            "100.80.1.2".parse().unwrap()
        ));
        assert!(!is_advertisable_interface(
            "en0",
            IpAddr::V6(Ipv6Addr::LOCALHOST)
        ));
        assert!(!is_advertisable_interface(
            "en0",
            "fe80::1".parse().unwrap()
        ));
        assert!(is_advertisable_interface(
            "en0",
            "192.168.1.4".parse().unwrap()
        ));
        assert!(is_advertisable_interface(
            "en0",
            "2001:db8::2".parse().unwrap()
        ));
    }

    #[tokio::test(flavor = "current_thread")]
    async fn server_can_bind_an_ephemeral_loopback_port_and_shutdown() {
        let root =
            std::env::temp_dir().join(format!("proofstack-direct-server-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let identity = Arc::new(DesktopIdentity::from_secret([4; 32]).unwrap());
        let registry = Arc::new(DeviceRegistry::load(&root).unwrap());
        let diagnostics = Arc::new(DirectDiagnostics::default());
        let callback: DirectPayloadCallback =
            Arc::new(|_peer, _payload| Box::pin(async { Ok(None) }));
        let handle = DirectServerHandle::start(
            DirectServerConfig {
                port: 0,
                ..DirectServerConfig::default()
            },
            identity,
            registry,
            callback,
            diagnostics,
        )
        .await
        .unwrap();
        assert!(handle.local_addr().ip().is_loopback());
        assert_ne!(handle.local_addr().port(), 0);
        assert!(handle.advertised_endpoints().unwrap().is_empty());
        let port = handle.local_addr().port();
        handle.shutdown().await;
        let restarted = DirectServerHandle::start(
            DirectServerConfig {
                port,
                ..DirectServerConfig::default()
            },
            Arc::new(DesktopIdentity::from_secret([4; 32]).unwrap()),
            Arc::new(DeviceRegistry::load(&root).unwrap()),
            Arc::new(|_peer, _payload| Box::pin(async { Ok(None) })),
            Arc::new(DirectDiagnostics::default()),
        )
        .await
        .expect("the listener should be recreatable after shutdown");
        restarted.shutdown().await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn lan_listener_binds_wildcard_and_reports_bounded_candidates() {
        let root = std::env::temp_dir().join(format!("proofstack-direct-lan-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let handle = DirectServerHandle::start(
            DirectServerConfig {
                port: 0,
                bind_lan: true,
                ..DirectServerConfig::default()
            },
            Arc::new(DesktopIdentity::from_secret([10; 32]).unwrap()),
            Arc::new(DeviceRegistry::load(&root).unwrap()),
            Arc::new(|_peer, _payload| Box::pin(async { Ok(None) })),
            Arc::new(DirectDiagnostics::default()),
        )
        .await
        .unwrap();
        assert!(handle.local_addr().ip().is_unspecified());
        let endpoints = handle.advertised_endpoints().unwrap();
        assert!(endpoints.len() <= MAX_ADVERTISED_ENDPOINTS);
        assert!(endpoints
            .iter()
            .all(|endpoint| endpoint.starts_with("ws://")));
        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn listener_bind_failure_is_returned_to_the_supervisor() {
        let root = std::env::temp_dir().join(format!("proofstack-direct-bind-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let callback: DirectPayloadCallback =
            Arc::new(|_peer, _payload| Box::pin(async { Ok(None) }));
        let first = DirectServerHandle::start(
            DirectServerConfig {
                port: 0,
                ..DirectServerConfig::default()
            },
            Arc::new(DesktopIdentity::from_secret([6; 32]).unwrap()),
            Arc::new(DeviceRegistry::load(&root).unwrap()),
            callback.clone(),
            Arc::new(DirectDiagnostics::default()),
        )
        .await
        .unwrap();
        let occupied_port = first.local_addr().port();
        let second = DirectServerHandle::start(
            DirectServerConfig {
                port: occupied_port,
                ..DirectServerConfig::default()
            },
            Arc::new(DesktopIdentity::from_secret([7; 32]).unwrap()),
            Arc::new(DeviceRegistry::load(&root).unwrap()),
            callback,
            Arc::new(DirectDiagnostics::default()),
        )
        .await;
        assert!(second.is_err());
        first.shutdown().await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn shutdown_closes_authenticated_connections() {
        let root =
            std::env::temp_dir().join(format!("proofstack-direct-shutdown-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let identity = Arc::new(DesktopIdentity::from_secret([5; 32]).unwrap());
        let desktop_public_key = identity.public_key();
        let registry = Arc::new(DeviceRegistry::load(&root).unwrap());
        let issued = registry
            .issue_pairing_device("Shutdown phone", vec!["remote".to_string()])
            .unwrap();
        let callback: DirectPayloadCallback =
            Arc::new(|_peer, _payload| Box::pin(async { Ok(None) }));
        let handle = DirectServerHandle::start(
            DirectServerConfig {
                port: 0,
                ..DirectServerConfig::default()
            },
            identity,
            registry,
            callback,
            Arc::new(DirectDiagnostics::default()),
        )
        .await
        .unwrap();
        let (mut socket, _client, _resume) = open_and_authenticate(
            handle.local_addr(),
            desktop_public_key,
            ClientAuthMode::Pair,
            &issued.device.device_id,
            &issued.pairing_credential,
        )
        .await;
        assert_eq!(handle.connection_count(), 1);

        handle.shutdown().await;
        let closed = timeout(Duration::from_secs(2), async {
            loop {
                match socket.next().await {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break true,
                    Some(Ok(Message::Ping(payload))) => {
                        let _ = socket.send(Message::Pong(payload)).await;
                    }
                    Some(Ok(_)) => {}
                }
            }
        })
        .await
        .expect("authenticated connection should close with the listener");
        assert!(closed);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn authenticated_push_resume_and_revoke_work_end_to_end() {
        let root = std::env::temp_dir().join(format!("proofstack-direct-push-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let identity = Arc::new(DesktopIdentity::from_secret([4; 32]).unwrap());
        let desktop_public_key = identity.public_key();
        let registry = Arc::new(DeviceRegistry::load(&root).unwrap());
        let issued = registry
            .issue_pairing_device("Pending phone", vec!["remote".to_string()])
            .unwrap();
        let diagnostics = Arc::new(DirectDiagnostics::default());
        let callback: DirectPayloadCallback =
            Arc::new(|_peer, payload| Box::pin(async move { Ok(Some(payload)) }));
        let handle = DirectServerHandle::start(
            DirectServerConfig {
                port: 0,
                ..DirectServerConfig::default()
            },
            identity,
            registry.clone(),
            callback,
            diagnostics,
        )
        .await
        .unwrap();

        let (mut first_socket, mut first_client, resume_credential) = open_and_authenticate(
            handle.local_addr(),
            desktop_public_key,
            ClientAuthMode::Pair,
            &issued.device.device_id,
            &issued.pairing_credential,
        )
        .await;
        let resume_credential = resume_credential.expect("pairing returns durable credential");
        let metadata = registry
            .list()
            .unwrap()
            .into_iter()
            .find(|device| device.device_id == issued.device.device_id)
            .unwrap();
        assert!(metadata.activated_at_ms.is_some());
        assert_eq!(metadata.platform.as_deref(), Some("ios"));
        assert_eq!(metadata.last_transport.as_deref(), Some("direct"));
        assert_eq!(metadata.scopes, vec!["remote".to_string()]);

        assert_eq!(
            handle
                .send_to_device(&issued.device.device_id, b"pushed")
                .unwrap(),
            1
        );
        let pushed = next_data_message(&mut first_socket).await;
        assert_eq!(first_client.open_payload(&pushed), b"pushed");
        assert_eq!(handle.broadcast(b"broadcast").unwrap(), 1);
        let broadcast = next_data_message(&mut first_socket).await;
        assert_eq!(first_client.open_payload(&broadcast), b"broadcast");

        first_socket.close(None).await.unwrap();
        tokio::task::yield_now().await;

        let (mut resumed_socket, _resumed_client, rotated_again) = open_and_authenticate(
            handle.local_addr(),
            desktop_public_key,
            ClientAuthMode::Resume,
            &issued.device.device_id,
            &resume_credential,
        )
        .await;
        assert!(rotated_again.is_none());
        registry.revoke(&issued.device.device_id).unwrap();
        assert!(handle.terminate_device(&issued.device.device_id) >= 1);
        loop {
            match resumed_socket.next().await.unwrap().unwrap() {
                Message::Close(Some(frame)) => {
                    assert_eq!(
                        u16::from(frame.code),
                        CloseReasonCode::DeviceRevoked.websocket_code()
                    );
                    assert_eq!(
                        frame.reason.as_str(),
                        CloseReasonCode::DeviceRevoked.reason()
                    );
                    break;
                }
                Message::Ping(payload) => {
                    resumed_socket.send(Message::Pong(payload)).await.unwrap();
                }
                _ => {}
            }
        }
        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn plaintext_limit_accepts_256k_and_rejects_one_byte_over_before_routing() {
        let root = std::env::temp_dir().join(format!("proofstack-direct-limit-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let identity = Arc::new(DesktopIdentity::from_secret([8; 32]).unwrap());
        let desktop_public_key = identity.public_key();
        let registry = Arc::new(DeviceRegistry::load(&root).unwrap());
        let issued = registry
            .issue_pairing_device("Boundary phone", vec!["remote".to_string()])
            .unwrap();
        let routed = Arc::new(AtomicUsize::new(0));
        let routed_for_callback = routed.clone();
        let callback: DirectPayloadCallback = Arc::new(move |_peer, payload| {
            let routed = routed_for_callback.clone();
            Box::pin(async move {
                routed.fetch_add(1, Ordering::SeqCst);
                assert_eq!(payload.len(), DEFAULT_MAX_MESSAGE_BYTES);
                Ok(Some(b"ack".to_vec()))
            })
        });
        let handle = DirectServerHandle::start(
            DirectServerConfig {
                port: 0,
                ..DirectServerConfig::default()
            },
            identity,
            registry,
            callback,
            Arc::new(DirectDiagnostics::default()),
        )
        .await
        .unwrap();
        let (mut socket, mut client, _resume) = open_and_authenticate(
            handle.local_addr(),
            desktop_public_key,
            ClientAuthMode::Pair,
            &issued.device.device_id,
            &issued.pairing_credential,
        )
        .await;

        let at_limit = vec![0x5a; DEFAULT_MAX_MESSAGE_BYTES];
        let encoded = client.seal_payload(&at_limit);
        assert!(encoded.len() > DEFAULT_MAX_MESSAGE_BYTES);
        socket.send(Message::Binary(encoded.into())).await.unwrap();
        let ack = next_data_message(&mut socket).await;
        assert_eq!(client.open_payload(&ack), b"ack");
        assert_eq!(routed.load(Ordering::SeqCst), 1);

        let too_large = vec![0x7b; DEFAULT_MAX_MESSAGE_BYTES + 1];
        let encoded = client.seal_payload(&too_large);
        socket.send(Message::Binary(encoded.into())).await.unwrap();
        loop {
            match socket.next().await.unwrap().unwrap() {
                Message::Close(Some(frame)) => {
                    assert_eq!(
                        u16::from(frame.code),
                        CloseReasonCode::FrameTooLarge.websocket_code()
                    );
                    break;
                }
                Message::Ping(payload) => socket.send(Message::Pong(payload)).await.unwrap(),
                _ => {}
            }
        }
        assert_eq!(routed.load(Ordering::SeqCst), 1);
        handle.shutdown().await;
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn close_reason_codes_are_stable_and_distinct() {
        let reasons = [
            CloseReasonCode::BadHandshake,
            CloseReasonCode::Unauthorized,
            CloseReasonCode::ProtocolIncompatible,
            CloseReasonCode::ReplayOrOutOfOrder,
            CloseReasonCode::CryptoFailure,
            CloseReasonCode::FrameTooLarge,
            CloseReasonCode::FrameLimit,
            CloseReasonCode::PreAuthTimeout,
            CloseReasonCode::LivenessTimeout,
            CloseReasonCode::ServerBusy,
            CloseReasonCode::DeviceRevoked,
            CloseReasonCode::Internal,
        ];
        let mut codes = reasons
            .iter()
            .map(|reason| reason.websocket_code())
            .collect::<Vec<_>>();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), reasons.len());
    }
}
