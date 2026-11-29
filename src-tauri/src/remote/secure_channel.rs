//! Transcript-bound X25519 secure channel shared by FlagForge AI remote transports.

use super::identity::DesktopIdentity;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
#[cfg(test)]
use x25519_dalek::PublicKey;

pub const SECURE_CHANNEL_VERSION: u16 = 1;
pub const CHANNEL_CONTEXT: &str = "proofstack-secure-channel/v1";
pub const DEFAULT_MAX_FRAMES: u64 = 1_000_000;
pub const MAX_HANDSHAKE_MESSAGE_BYTES: usize = 16 * 1024;
pub const MAX_CLIENT_NAME_CHARS: usize = 120;
pub const MAX_PLATFORM_CHARS: usize = 64;

const KEY_INFO: &[u8] = b"proofstack-secure-keys/v1";
const CLIENT_NONCE_PREFIX: [u8; 4] = *b"PSC1";
const SERVER_NONCE_PREFIX: [u8; 4] = *b"PSS1";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolCompatibility {
    pub protocol_version: u16,
    pub min_compatible_client_version: u16,
}

impl ProtocolCompatibility {
    pub const fn new(protocol_version: u16, min_compatible_client_version: u16) -> Self {
        Self {
            protocol_version,
            min_compatible_client_version,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClientHello {
    pub kind: String,
    pub channel_version: u16,
    pub context: String,
    pub client_ephemeral_key_b64: String,
    pub client_nonce_b64: String,
    pub protocol_version: u16,
    pub min_compatible_server_version: u16,
}

impl ClientHello {
    pub fn new(
        client_ephemeral_key: [u8; 32],
        client_nonce: [u8; 32],
        protocol_version: u16,
        min_compatible_server_version: u16,
    ) -> Self {
        Self {
            kind: "client_hello".to_string(),
            channel_version: SECURE_CHANNEL_VERSION,
            context: CHANNEL_CONTEXT.to_string(),
            client_ephemeral_key_b64: BASE64.encode(client_ephemeral_key),
            client_nonce_b64: BASE64.encode(client_nonce),
            protocol_version,
            min_compatible_server_version,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ServerHello {
    pub kind: String,
    pub channel_version: u16,
    pub context: String,
    pub desktop_public_key_b64: String,
    pub desktop_fingerprint: String,
    pub server_nonce_b64: String,
    pub protocol_version: u16,
    pub min_compatible_client_version: u16,
    pub transcript_hash_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServerHelloCore {
    kind: String,
    channel_version: u16,
    context: String,
    desktop_public_key_b64: String,
    desktop_fingerprint: String,
    server_nonce_b64: String,
    protocol_version: u16,
    min_compatible_client_version: u16,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClientAuthMode {
    Pair,
    Resume,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ClientAuthRequest {
    pub mode: ClientAuthMode,
    pub device_id: String,
    pub credential: String,
    pub client_name: String,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialVerification {
    pub resume_credential: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClientAuthentication {
    kind: String,
    mode: ClientAuthMode,
    device_id: String,
    credential: String,
    client_name: String,
    platform: String,
    transcript_hash_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ServerAuthenticated {
    kind: String,
    device_id: String,
    resume_credential: Option<String>,
    transcript_hash_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SecureFrame {
    pub kind: String,
    pub channel_version: u16,
    pub counter: u64,
    pub ciphertext_b64: String,
}

impl SecureFrame {
    pub fn encode(&self) -> Result<Vec<u8>, SecureChannelError> {
        serde_json::to_vec(self).map_err(|_| {
            SecureChannelError::new(
                CloseReasonCode::BadHandshake,
                "secure frame encoding failed",
            )
        })
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SecureChannelError> {
        let frame: Self = serde_json::from_slice(bytes).map_err(|_| {
            SecureChannelError::new(CloseReasonCode::BadHandshake, "invalid secure frame")
        })?;
        if frame.kind != "secure_frame" || frame.channel_version != SECURE_CHANNEL_VERSION {
            return Err(SecureChannelError::new(
                CloseReasonCode::BadHandshake,
                "unsupported secure frame",
            ));
        }
        Ok(frame)
    }
}

pub struct ServerHandshake;

impl ServerHandshake {
    pub fn begin(
        identity: &DesktopIdentity,
        client_hello_bytes: &[u8],
        compatibility: ProtocolCompatibility,
        max_frames: u64,
    ) -> Result<(ServerHello, PendingServerHandshake), SecureChannelError> {
        if client_hello_bytes.len() > MAX_HANDSHAKE_MESSAGE_BYTES {
            return Err(SecureChannelError::new(
                CloseReasonCode::FrameTooLarge,
                "client hello exceeds handshake limit",
            ));
        }
        if max_frames < 2 {
            return Err(SecureChannelError::new(
                CloseReasonCode::Internal,
                "secure channel frame limit is too small",
            ));
        }
        let hello: ClientHello = serde_json::from_slice(client_hello_bytes).map_err(|_| {
            SecureChannelError::new(CloseReasonCode::BadHandshake, "invalid client hello")
        })?;
        validate_client_hello(&hello, compatibility)?;
        let client_public = decode_32(&hello.client_ephemeral_key_b64, "client ephemeral key")?;
        let client_nonce = decode_32(&hello.client_nonce_b64, "client nonce")?;
        let shared_secret = identity.shared_secret(client_public);
        if shared_secret.iter().all(|byte| *byte == 0) {
            return Err(SecureChannelError::new(
                CloseReasonCode::CryptoFailure,
                "non-contributory X25519 peer key",
            ));
        }
        let server_nonce: [u8; 32] = rand::random();
        let core = ServerHelloCore {
            kind: "server_hello".to_string(),
            channel_version: SECURE_CHANNEL_VERSION,
            context: CHANNEL_CONTEXT.to_string(),
            desktop_public_key_b64: identity.public_key_b64(),
            desktop_fingerprint: identity.fingerprint(),
            server_nonce_b64: BASE64.encode(server_nonce),
            protocol_version: compatibility.protocol_version,
            min_compatible_client_version: compatibility.min_compatible_client_version,
        };
        let transcript_hash = transcript_hash(&hello, &core)?;
        let keys = derive_keys(shared_secret, client_nonce, server_nonce, transcript_hash)?;
        let server_hello = ServerHello {
            kind: core.kind,
            channel_version: core.channel_version,
            context: core.context,
            desktop_public_key_b64: core.desktop_public_key_b64,
            desktop_fingerprint: core.desktop_fingerprint,
            server_nonce_b64: core.server_nonce_b64,
            protocol_version: core.protocol_version,
            min_compatible_client_version: core.min_compatible_client_version,
            transcript_hash_b64: BASE64.encode(transcript_hash),
        };
        Ok((
            server_hello,
            PendingServerHandshake {
                keys,
                transcript_hash,
                max_frames,
            },
        ))
    }
}

pub struct PendingServerHandshake {
    keys: DirectionalKeys,
    transcript_hash: [u8; 32],
    max_frames: u64,
}

impl PendingServerHandshake {
    pub fn finish<F, E>(
        self,
        client_auth_frame: &[u8],
        verify: F,
    ) -> Result<HandshakeComplete, SecureChannelError>
    where
        F: FnOnce(&ClientAuthRequest) -> Result<Option<CredentialVerification>, E>,
        E: fmt::Display,
    {
        let frame = SecureFrame::decode(client_auth_frame)?;
        if frame.counter != 0 {
            return Err(SecureChannelError::new(
                CloseReasonCode::ReplayOrOutOfOrder,
                "client authentication counter must start at zero",
            ));
        }
        let plaintext = open_with_key(
            &self.keys.client_to_server,
            self.transcript_hash,
            Direction::ClientToServer,
            &frame,
        )?;
        let auth: ClientAuthentication = serde_json::from_slice(&plaintext).map_err(|_| {
            SecureChannelError::new(
                CloseReasonCode::BadHandshake,
                "invalid client authentication",
            )
        })?;
        if auth.kind != "client_auth"
            || auth.device_id.is_empty()
            || auth.credential.is_empty()
            || auth.device_id.chars().count() > 128
            || auth.credential.chars().count() > 256
            || auth.client_name.trim().is_empty()
            || auth.client_name.chars().count() > MAX_CLIENT_NAME_CHARS
            || auth.platform.trim().is_empty()
            || auth.platform.chars().count() > MAX_PLATFORM_CHARS
            || auth.transcript_hash_b64 != BASE64.encode(self.transcript_hash)
        {
            return Err(SecureChannelError::new(
                CloseReasonCode::BadHandshake,
                "client authentication is not bound to this handshake",
            ));
        }
        let request = ClientAuthRequest {
            mode: auth.mode,
            device_id: auth.device_id.clone(),
            credential: auth.credential,
            client_name: auth.client_name,
            platform: auth.platform,
        };
        let verification = verify(&request).map_err(|error| {
            SecureChannelError::new(
                CloseReasonCode::Internal,
                format!("credential verification failed: {error}"),
            )
        })?;
        let Some(verification) = verification else {
            return Err(SecureChannelError::new(
                CloseReasonCode::Unauthorized,
                "device credential rejected",
            ));
        };
        if request.mode == ClientAuthMode::Pair
            && verification
                .resume_credential
                .as_ref()
                .map_or(true, |credential| credential.is_empty())
        {
            return Err(SecureChannelError::new(
                CloseReasonCode::Internal,
                "pairing activation did not return a resume credential",
            ));
        }
        if request.mode == ClientAuthMode::Resume && verification.resume_credential.is_some() {
            return Err(SecureChannelError::new(
                CloseReasonCode::Internal,
                "resume authentication attempted credential rotation",
            ));
        }

        let server_auth = ServerAuthenticated {
            kind: "server_authenticated".to_string(),
            device_id: request.device_id.clone(),
            resume_credential: verification.resume_credential,
            transcript_hash_b64: BASE64.encode(self.transcript_hash),
        };
        let server_auth_bytes = serde_json::to_vec(&server_auth).map_err(|_| {
            SecureChannelError::new(CloseReasonCode::Internal, "server auth encoding failed")
        })?;
        let server_auth_frame = seal_with_key(
            &self.keys.server_to_client,
            self.transcript_hash,
            Direction::ServerToClient,
            0,
            &server_auth_bytes,
        )?
        .encode()?;
        Ok(HandshakeComplete {
            device_id: request.device_id,
            server_auth_frame,
            channel: AuthenticatedChannel {
                keys: self.keys,
                transcript_hash: self.transcript_hash,
                inbound_counter: 1,
                outbound_counter: 1,
                max_frames: self.max_frames,
            },
        })
    }
}

pub struct HandshakeComplete {
    pub device_id: String,
    pub server_auth_frame: Vec<u8>,
    pub channel: AuthenticatedChannel,
}

pub struct AuthenticatedChannel {
    keys: DirectionalKeys,
    transcript_hash: [u8; 32],
    inbound_counter: u64,
    outbound_counter: u64,
    max_frames: u64,
}

impl AuthenticatedChannel {
    pub fn open(&mut self, encoded_frame: &[u8]) -> Result<Vec<u8>, SecureChannelError> {
        if self.inbound_counter >= self.max_frames {
            return Err(SecureChannelError::new(
                CloseReasonCode::FrameLimit,
                "secure channel inbound frame limit reached",
            ));
        }
        let frame = SecureFrame::decode(encoded_frame)?;
        if frame.counter != self.inbound_counter {
            return Err(SecureChannelError::new(
                CloseReasonCode::ReplayOrOutOfOrder,
                if frame.counter < self.inbound_counter {
                    "replayed secure frame"
                } else {
                    "out-of-order secure frame"
                },
            ));
        }
        let plaintext = open_with_key(
            &self.keys.client_to_server,
            self.transcript_hash,
            Direction::ClientToServer,
            &frame,
        )?;
        self.inbound_counter += 1;
        Ok(plaintext)
    }

    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, SecureChannelError> {
        if self.outbound_counter >= self.max_frames {
            return Err(SecureChannelError::new(
                CloseReasonCode::FrameLimit,
                "secure channel outbound frame limit reached",
            ));
        }
        let frame = seal_with_key(
            &self.keys.server_to_client,
            self.transcript_hash,
            Direction::ServerToClient,
            self.outbound_counter,
            plaintext,
        )?;
        self.outbound_counter += 1;
        frame.encode()
    }

    pub fn next_inbound_counter(&self) -> u64 {
        self.inbound_counter
    }

    pub fn next_outbound_counter(&self) -> u64 {
        self.outbound_counter
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReasonCode {
    BadHandshake,
    Unauthorized,
    ProtocolIncompatible,
    ReplayOrOutOfOrder,
    CryptoFailure,
    FrameTooLarge,
    FrameLimit,
    PreAuthTimeout,
    LivenessTimeout,
    ServerBusy,
    DeviceRevoked,
    Internal,
}

impl CloseReasonCode {
    pub const fn websocket_code(self) -> u16 {
        match self {
            Self::BadHandshake => 4400,
            Self::Unauthorized => 4401,
            Self::ProtocolIncompatible => 4402,
            Self::ReplayOrOutOfOrder => 4403,
            Self::CryptoFailure => 4404,
            Self::FrameTooLarge => 4405,
            Self::FrameLimit => 4406,
            Self::PreAuthTimeout => 4407,
            Self::LivenessTimeout => 4408,
            Self::ServerBusy => 4409,
            Self::DeviceRevoked => 4410,
            Self::Internal => 4411,
        }
    }

    pub const fn reason(self) -> &'static str {
        match self {
            Self::BadHandshake => "bad_handshake",
            Self::Unauthorized => "unauthorized",
            Self::ProtocolIncompatible => "protocol_incompatible",
            Self::ReplayOrOutOfOrder => "replay_or_out_of_order",
            Self::CryptoFailure => "crypto_failure",
            Self::FrameTooLarge => "frame_too_large",
            Self::FrameLimit => "frame_limit",
            Self::PreAuthTimeout => "preauth_timeout",
            Self::LivenessTimeout => "liveness_timeout",
            Self::ServerBusy => "server_busy",
            Self::DeviceRevoked => "device_revoked",
            Self::Internal => "internal_error",
        }
    }
}

#[derive(Debug)]
pub struct SecureChannelError {
    pub code: CloseReasonCode,
    pub message: String,
}

impl SecureChannelError {
    pub fn new(code: CloseReasonCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for SecureChannelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code.reason(), self.message)
    }
}

impl std::error::Error for SecureChannelError {}

#[derive(Clone)]
struct DirectionalKeys {
    client_to_server: [u8; 32],
    server_to_client: [u8; 32],
}

#[derive(Clone, Copy)]
enum Direction {
    ClientToServer,
    ServerToClient,
}

fn validate_client_hello(
    hello: &ClientHello,
    server: ProtocolCompatibility,
) -> Result<(), SecureChannelError> {
    if hello.kind != "client_hello"
        || hello.channel_version != SECURE_CHANNEL_VERSION
        || hello.context != CHANNEL_CONTEXT
    {
        return Err(SecureChannelError::new(
            CloseReasonCode::BadHandshake,
            "unsupported client hello",
        ));
    }
    if hello.protocol_version < server.min_compatible_client_version
        || server.protocol_version < hello.min_compatible_server_version
    {
        return Err(SecureChannelError::new(
            CloseReasonCode::ProtocolIncompatible,
            "direct protocol compatibility windows do not overlap",
        ));
    }
    Ok(())
}

fn transcript_hash(
    client: &ClientHello,
    server: &ServerHelloCore,
) -> Result<[u8; 32], SecureChannelError> {
    let client_bytes = serde_json::to_vec(client).map_err(|_| {
        SecureChannelError::new(
            CloseReasonCode::Internal,
            "client transcript encoding failed",
        )
    })?;
    let server_bytes = serde_json::to_vec(server).map_err(|_| {
        SecureChannelError::new(
            CloseReasonCode::Internal,
            "server transcript encoding failed",
        )
    })?;
    let mut hasher = Sha256::new();
    hasher.update(CHANNEL_CONTEXT.as_bytes());
    hasher.update((client_bytes.len() as u64).to_be_bytes());
    hasher.update(client_bytes);
    hasher.update((server_bytes.len() as u64).to_be_bytes());
    hasher.update(server_bytes);
    Ok(hasher.finalize().into())
}

fn derive_keys(
    shared_secret: [u8; 32],
    client_nonce: [u8; 32],
    server_nonce: [u8; 32],
    transcript_hash: [u8; 32],
) -> Result<DirectionalKeys, SecureChannelError> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(&client_nonce);
    salt[32..].copy_from_slice(&server_nonce);
    let hkdf = Hkdf::<Sha256>::new(Some(&salt), &shared_secret);
    let mut info = Vec::with_capacity(KEY_INFO.len() + transcript_hash.len());
    info.extend_from_slice(KEY_INFO);
    info.extend_from_slice(&transcript_hash);
    let mut material = [0u8; 64];
    hkdf.expand(&info, &mut material).map_err(|_| {
        SecureChannelError::new(CloseReasonCode::CryptoFailure, "HKDF expansion failed")
    })?;
    let mut client_to_server = [0u8; 32];
    let mut server_to_client = [0u8; 32];
    client_to_server.copy_from_slice(&material[..32]);
    server_to_client.copy_from_slice(&material[32..]);
    Ok(DirectionalKeys {
        client_to_server,
        server_to_client,
    })
}

fn seal_with_key(
    key: &[u8; 32],
    transcript_hash: [u8; 32],
    direction: Direction,
    counter: u64,
    plaintext: &[u8],
) -> Result<SecureFrame, SecureChannelError> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce_bytes = nonce_for(direction, counter);
    let aad = aad_for(transcript_hash, direction, counter);
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| {
            SecureChannelError::new(CloseReasonCode::CryptoFailure, "frame encryption failed")
        })?;
    Ok(SecureFrame {
        kind: "secure_frame".to_string(),
        channel_version: SECURE_CHANNEL_VERSION,
        counter,
        ciphertext_b64: BASE64.encode(ciphertext),
    })
}

fn open_with_key(
    key: &[u8; 32],
    transcript_hash: [u8; 32],
    direction: Direction,
    frame: &SecureFrame,
) -> Result<Vec<u8>, SecureChannelError> {
    let ciphertext = BASE64.decode(&frame.ciphertext_b64).map_err(|_| {
        SecureChannelError::new(
            CloseReasonCode::CryptoFailure,
            "invalid encrypted frame encoding",
        )
    })?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let nonce_bytes = nonce_for(direction, frame.counter);
    let aad = aad_for(transcript_hash, direction, frame.counter);
    cipher
        .decrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &ciphertext,
                aad: &aad,
            },
        )
        .map_err(|_| {
            SecureChannelError::new(
                CloseReasonCode::CryptoFailure,
                "frame authentication failed",
            )
        })
}

fn nonce_for(direction: Direction, counter: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..4].copy_from_slice(match direction {
        Direction::ClientToServer => &CLIENT_NONCE_PREFIX,
        Direction::ServerToClient => &SERVER_NONCE_PREFIX,
    });
    nonce[4..].copy_from_slice(&counter.to_be_bytes());
    nonce
}

fn aad_for(transcript_hash: [u8; 32], direction: Direction, counter: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(CHANNEL_CONTEXT.len() + 32 + 9);
    aad.extend_from_slice(CHANNEL_CONTEXT.as_bytes());
    aad.extend_from_slice(&transcript_hash);
    aad.push(match direction {
        Direction::ClientToServer => 1,
        Direction::ServerToClient => 2,
    });
    aad.extend_from_slice(&counter.to_be_bytes());
    aad
}

fn decode_32(value: &str, label: &str) -> Result<[u8; 32], SecureChannelError> {
    let bytes = BASE64.decode(value).map_err(|_| {
        SecureChannelError::new(
            CloseReasonCode::BadHandshake,
            format!("invalid {label} encoding"),
        )
    })?;
    bytes.try_into().map_err(|_| {
        SecureChannelError::new(
            CloseReasonCode::BadHandshake,
            format!("invalid {label} length"),
        )
    })
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use x25519_dalek::StaticSecret;

    pub struct TestClientChannel {
        secret_key: [u8; 32],
        hello: ClientHello,
        keys: Option<DirectionalKeys>,
        transcript_hash: Option<[u8; 32]>,
        inbound_counter: u64,
        outbound_counter: u64,
    }

    impl TestClientChannel {
        pub fn new(protocol_version: u16, min_server_version: u16) -> Self {
            let secret_key: [u8; 32] = rand::random();
            let public_key = PublicKey::from(&StaticSecret::from(secret_key)).to_bytes();
            Self {
                secret_key,
                hello: ClientHello::new(
                    public_key,
                    rand::random(),
                    protocol_version,
                    min_server_version,
                ),
                keys: None,
                transcript_hash: None,
                inbound_counter: 0,
                outbound_counter: 0,
            }
        }

        pub fn hello_bytes(&self) -> Vec<u8> {
            serde_json::to_vec(&self.hello).unwrap()
        }

        pub fn accept_server_hello_and_build_auth(
            &mut self,
            server_hello_bytes: &[u8],
            expected_desktop_public_key: [u8; 32],
            mode: ClientAuthMode,
            device_id: &str,
            credential: &str,
            client_name: &str,
            platform: &str,
        ) -> Vec<u8> {
            let server: ServerHello = serde_json::from_slice(server_hello_bytes).unwrap();
            assert_eq!(server.kind, "server_hello");
            assert_eq!(server.context, CHANNEL_CONTEXT);
            assert_eq!(
                server.desktop_public_key_b64,
                BASE64.encode(expected_desktop_public_key)
            );
            let core = ServerHelloCore {
                kind: server.kind.clone(),
                channel_version: server.channel_version,
                context: server.context.clone(),
                desktop_public_key_b64: server.desktop_public_key_b64.clone(),
                desktop_fingerprint: server.desktop_fingerprint.clone(),
                server_nonce_b64: server.server_nonce_b64.clone(),
                protocol_version: server.protocol_version,
                min_compatible_client_version: server.min_compatible_client_version,
            };
            let transcript = transcript_hash(&self.hello, &core).unwrap();
            assert_eq!(BASE64.encode(transcript), server.transcript_hash_b64);
            let shared = StaticSecret::from(self.secret_key)
                .diffie_hellman(&PublicKey::from(expected_desktop_public_key))
                .to_bytes();
            let client_nonce = decode_32(&self.hello.client_nonce_b64, "client nonce").unwrap();
            let server_nonce = decode_32(&server.server_nonce_b64, "server nonce").unwrap();
            let keys = derive_keys(shared, client_nonce, server_nonce, transcript).unwrap();
            let auth = ClientAuthentication {
                kind: "client_auth".to_string(),
                mode,
                device_id: device_id.to_string(),
                credential: credential.to_string(),
                client_name: client_name.to_string(),
                platform: platform.to_string(),
                transcript_hash_b64: BASE64.encode(transcript),
            };
            let frame = seal_with_key(
                &keys.client_to_server,
                transcript,
                Direction::ClientToServer,
                0,
                &serde_json::to_vec(&auth).unwrap(),
            )
            .unwrap();
            self.keys = Some(keys);
            self.transcript_hash = Some(transcript);
            self.outbound_counter = 1;
            frame.encode().unwrap()
        }

        pub fn accept_server_authenticated(
            &mut self,
            encoded_frame: &[u8],
        ) -> (String, Option<String>) {
            let keys = self.keys.as_ref().unwrap();
            let transcript = self.transcript_hash.unwrap();
            let frame = SecureFrame::decode(encoded_frame).unwrap();
            assert_eq!(frame.counter, 0);
            let plaintext = open_with_key(
                &keys.server_to_client,
                transcript,
                Direction::ServerToClient,
                &frame,
            )
            .unwrap();
            let auth: ServerAuthenticated = serde_json::from_slice(&plaintext).unwrap();
            assert_eq!(auth.kind, "server_authenticated");
            assert_eq!(auth.transcript_hash_b64, BASE64.encode(transcript));
            self.inbound_counter = 1;
            (auth.device_id, auth.resume_credential)
        }

        pub fn seal_payload(&mut self, plaintext: &[u8]) -> Vec<u8> {
            let frame = seal_with_key(
                &self.keys.as_ref().unwrap().client_to_server,
                self.transcript_hash.unwrap(),
                Direction::ClientToServer,
                self.outbound_counter,
                plaintext,
            )
            .unwrap();
            self.outbound_counter += 1;
            frame.encode().unwrap()
        }

        pub fn open_payload(&mut self, encoded_frame: &[u8]) -> Vec<u8> {
            let frame = SecureFrame::decode(encoded_frame).unwrap();
            assert_eq!(frame.counter, self.inbound_counter);
            let plaintext = open_with_key(
                &self.keys.as_ref().unwrap().server_to_client,
                self.transcript_hash.unwrap(),
                Direction::ServerToClient,
                &frame,
            )
            .unwrap();
            self.inbound_counter += 1;
            plaintext
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x25519_dalek::StaticSecret;

    fn client_keys(
        client_secret_bytes: [u8; 32],
        hello: &ClientHello,
        server: &ServerHello,
    ) -> (DirectionalKeys, [u8; 32]) {
        let client_secret = StaticSecret::from(client_secret_bytes);
        let server_public = decode_32(&server.desktop_public_key_b64, "server key").unwrap();
        let shared = client_secret
            .diffie_hellman(&PublicKey::from(server_public))
            .to_bytes();
        let client_nonce = decode_32(&hello.client_nonce_b64, "client nonce").unwrap();
        let server_nonce = decode_32(&server.server_nonce_b64, "server nonce").unwrap();
        let transcript: [u8; 32] = BASE64
            .decode(&server.transcript_hash_b64)
            .unwrap()
            .try_into()
            .unwrap();
        (
            derive_keys(shared, client_nonce, server_nonce, transcript).unwrap(),
            transcript,
        )
    }

    #[test]
    fn handshake_encrypts_credentials_and_rejects_replay() {
        let identity = DesktopIdentity::from_secret([7; 32]).unwrap();
        let client_secret = [9; 32];
        let client_public = PublicKey::from(&StaticSecret::from(client_secret)).to_bytes();
        let hello = ClientHello::new(client_public, [3; 32], 1, 1);
        let hello_bytes = serde_json::to_vec(&hello).unwrap();
        let (server_hello, pending) = ServerHandshake::begin(
            &identity,
            &hello_bytes,
            ProtocolCompatibility::new(1, 1),
            100,
        )
        .unwrap();
        assert_eq!(server_hello.desktop_fingerprint, identity.fingerprint());
        let (keys, transcript) = client_keys(client_secret, &hello, &server_hello);
        let auth = ClientAuthentication {
            kind: "client_auth".to_string(),
            mode: ClientAuthMode::Pair,
            device_id: "device-1".to_string(),
            credential: "super-secret-device-credential".to_string(),
            client_name: "Phone".to_string(),
            platform: "ios".to_string(),
            transcript_hash_b64: BASE64.encode(transcript),
        };
        let auth_plaintext = serde_json::to_vec(&auth).unwrap();
        let auth_frame = seal_with_key(
            &keys.client_to_server,
            transcript,
            Direction::ClientToServer,
            0,
            &auth_plaintext,
        )
        .unwrap()
        .encode()
        .unwrap();
        assert!(!String::from_utf8_lossy(&auth_frame).contains("super-secret"));
        let mut complete = pending
            .finish(&auth_frame, |request| {
                Ok::<Option<CredentialVerification>, &'static str>(
                    (request.device_id == "device-1"
                        && request.credential == "super-secret-device-credential"
                        && request.mode == ClientAuthMode::Pair)
                        .then_some(CredentialVerification {
                            resume_credential: Some("durable-resume-secret".to_string()),
                        }),
                )
            })
            .unwrap();
        assert_eq!(complete.device_id, "device-1");

        let client_payload = seal_with_key(
            &keys.client_to_server,
            transcript,
            Direction::ClientToServer,
            1,
            b"hello",
        )
        .unwrap()
        .encode()
        .unwrap();
        assert_eq!(complete.channel.open(&client_payload).unwrap(), b"hello");
        let replay = complete.channel.open(&client_payload).unwrap_err();
        assert_eq!(replay.code, CloseReasonCode::ReplayOrOutOfOrder);

        let server_payload = complete.channel.seal(b"world").unwrap();
        let server_frame = SecureFrame::decode(&server_payload).unwrap();
        assert_eq!(server_frame.counter, 1);
        assert_eq!(
            open_with_key(
                &keys.server_to_client,
                transcript,
                Direction::ServerToClient,
                &server_frame,
            )
            .unwrap(),
            b"world"
        );
    }

    #[test]
    fn incompatible_protocol_is_rejected_before_auth() {
        let identity = DesktopIdentity::from_secret([1; 32]).unwrap();
        let client_public = PublicKey::from(&StaticSecret::from([2; 32])).to_bytes();
        let hello = ClientHello::new(client_public, [4; 32], 1, 3);
        let error = ServerHandshake::begin(
            &identity,
            &serde_json::to_vec(&hello).unwrap(),
            ProtocolCompatibility::new(2, 1),
            10,
        )
        .err()
        .unwrap();
        assert_eq!(error.code, CloseReasonCode::ProtocolIncompatible);
    }

    #[test]
    fn frame_limit_is_enforced() {
        let identity = DesktopIdentity::from_secret([7; 32]).unwrap();
        let client_secret = [9; 32];
        let client_public = PublicKey::from(&StaticSecret::from(client_secret)).to_bytes();
        let hello = ClientHello::new(client_public, [3; 32], 1, 1);
        let (server_hello, pending) = ServerHandshake::begin(
            &identity,
            &serde_json::to_vec(&hello).unwrap(),
            ProtocolCompatibility::new(1, 1),
            2,
        )
        .unwrap();
        let (keys, transcript) = client_keys(client_secret, &hello, &server_hello);
        let auth = ClientAuthentication {
            kind: "client_auth".to_string(),
            mode: ClientAuthMode::Resume,
            device_id: "d".to_string(),
            credential: "c".to_string(),
            client_name: "Phone".to_string(),
            platform: "ios".to_string(),
            transcript_hash_b64: BASE64.encode(transcript),
        };
        let auth_frame = seal_with_key(
            &keys.client_to_server,
            transcript,
            Direction::ClientToServer,
            0,
            &serde_json::to_vec(&auth).unwrap(),
        )
        .unwrap()
        .encode()
        .unwrap();
        let mut complete = pending
            .finish(&auth_frame, |_request| {
                Ok::<Option<CredentialVerification>, &'static str>(Some(CredentialVerification {
                    resume_credential: None,
                }))
            })
            .unwrap();
        complete.channel.seal(b"last").unwrap();
        assert_eq!(
            complete.channel.seal(b"too-many").unwrap_err().code,
            CloseReasonCode::FrameLimit
        );
    }
}
