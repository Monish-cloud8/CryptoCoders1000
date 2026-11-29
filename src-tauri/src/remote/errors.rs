//! Stable errors for a future transport adapter.

use serde::{Deserialize, Serialize};
use std::fmt;

pub type RemoteResult<T> = Result<T, RemoteError>;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RemoteError {
    NotFound,
    InvalidRequest,
    UnsupportedProtocolVersion,
    UnsupportedOperation,
    MalformedPayload,
    MessageTooLarge,
    ProjectNotFound,
    SessionNotFound,
    ConversationNotFound,
    SessionUnavailable,
    DeviceOffline,
    AuthenticationFailed,
    PairingInvalid,
    PairingExpired,
    PairingUsed,
    RateLimited,
    ResyncRequired,
    DuplicateRequest,
    ProviderUnavailable,
    PermissionDenied,
    Conflict,
    Internal,
}

impl RemoteError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::InvalidRequest => "invalid_request",
            Self::UnsupportedProtocolVersion => "unsupported_protocol_version",
            Self::UnsupportedOperation => "unsupported_operation",
            Self::MalformedPayload => "malformed_payload",
            Self::MessageTooLarge => "message_too_large",
            Self::ProjectNotFound => "project_not_found",
            Self::SessionNotFound => "session_not_found",
            Self::ConversationNotFound => "conversation_not_found",
            Self::SessionUnavailable => "session_unavailable",
            Self::DeviceOffline => "device_offline",
            Self::AuthenticationFailed => "authentication_failed",
            Self::PairingInvalid => "pairing_invalid",
            Self::PairingExpired => "pairing_expired",
            Self::PairingUsed => "pairing_used",
            Self::RateLimited => "rate_limited",
            Self::ResyncRequired => "resync_required",
            Self::DuplicateRequest => "duplicate_request",
            Self::ProviderUnavailable => "provider_unavailable",
            Self::PermissionDenied => "permission_denied",
            Self::Conflict => "conflict",
            Self::Internal => "internal",
        }
    }
}

impl fmt::Display for RemoteError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for RemoteError {}
