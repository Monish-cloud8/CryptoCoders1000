//! Per-device direct-access credentials.
//!
//! The registry persists only a SHA-256 credential hash and non-secret device
//! metadata. The raw credential exists only in the one-time issuance result and
//! on the paired client.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

const REGISTRY_VERSION: u8 = 1;
const REGISTRY_DIRECTORY: &str = "remote";
const REGISTRY_FILENAME: &str = "device-registry-v1.json";
pub const DEFAULT_PAIRING_TTL: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeviceMetadata {
    pub device_id: String,
    pub name: String,
    pub platform: Option<String>,
    pub scopes: Vec<String>,
    pub created_at_ms: u64,
    pub pairing_expires_at_ms: Option<u64>,
    pub activated_at_ms: Option<u64>,
    pub last_seen_at_ms: Option<u64>,
    pub last_transport: Option<String>,
    pub revoked_at_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssuedPairingCredential {
    pub device: DeviceMetadata,
    pub pairing_credential: String,
    pub expires_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingActivation {
    pub device: DeviceMetadata,
    pub resume_credential: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StoredDevice {
    device_id: String,
    name: String,
    platform: Option<String>,
    scopes: Vec<String>,
    pending_credential_hash_b64: Option<String>,
    durable_credential_hash_b64: Option<String>,
    created_at_ms: u64,
    pairing_expires_at_ms: Option<u64>,
    activated_at_ms: Option<u64>,
    last_seen_at_ms: Option<u64>,
    last_transport: Option<String>,
    revoked_at_ms: Option<u64>,
}

impl StoredDevice {
    fn metadata(&self) -> DeviceMetadata {
        DeviceMetadata {
            device_id: self.device_id.clone(),
            name: self.name.clone(),
            platform: self.platform.clone(),
            scopes: self.scopes.clone(),
            created_at_ms: self.created_at_ms,
            pairing_expires_at_ms: self.pairing_expires_at_ms,
            activated_at_ms: self.activated_at_ms,
            last_seen_at_ms: self.last_seen_at_ms,
            last_transport: self.last_transport.clone(),
            revoked_at_ms: self.revoked_at_ms,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegistryFile {
    version: u8,
    devices: Vec<StoredDevice>,
}

pub struct DeviceRegistry {
    path: PathBuf,
    devices: Mutex<Vec<StoredDevice>>,
}

impl fmt::Debug for DeviceRegistry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DeviceRegistry")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl DeviceRegistry {
    pub fn load(app_data_dir: &Path) -> Result<Self, RegistryError> {
        let path = app_data_dir
            .join(REGISTRY_DIRECTORY)
            .join(REGISTRY_FILENAME);
        let devices = if path.exists() {
            read_registry(&path)?
        } else {
            Vec::new()
        };
        Ok(Self {
            path,
            devices: Mutex::new(devices),
        })
    }

    pub fn issue_pairing_device(
        &self,
        name: impl Into<String>,
        scopes: Vec<String>,
    ) -> Result<IssuedPairingCredential, RegistryError> {
        self.issue_pairing_device_with_ttl(name, scopes, DEFAULT_PAIRING_TTL)
    }

    pub fn issue_pairing_device_with_ttl(
        &self,
        name: impl Into<String>,
        scopes: Vec<String>,
        ttl: Duration,
    ) -> Result<IssuedPairingCredential, RegistryError> {
        let credential = fresh_credential();
        let now = now_ms();
        let expires_at_ms = now.saturating_add(ttl.as_millis().try_into().unwrap_or(u64::MAX));
        let stored = StoredDevice {
            device_id: Uuid::new_v4().to_string(),
            name: sanitize_name(name.into()),
            platform: None,
            scopes: sanitize_scopes(scopes),
            pending_credential_hash_b64: Some(hash_credential(&credential)),
            durable_credential_hash_b64: None,
            created_at_ms: now,
            pairing_expires_at_ms: Some(expires_at_ms),
            activated_at_ms: None,
            last_seen_at_ms: None,
            last_transport: None,
            revoked_at_ms: None,
        };

        let mut guard = self.devices.lock().map_err(|_| RegistryError::Poisoned)?;
        let mut next = guard.clone();
        next.push(stored.clone());
        persist_registry(&self.path, &next)?;
        *guard = next;
        Ok(IssuedPairingCredential {
            device: stored.metadata(),
            pairing_credential: credential,
            expires_at_ms,
        })
    }

    pub fn activate_pairing(
        &self,
        device_id: &str,
        pairing_credential: &str,
        client_name: &str,
        platform: &str,
        transport: &str,
    ) -> Result<Option<PairingActivation>, RegistryError> {
        let presented = credential_digest(pairing_credential);
        let mut guard = self.devices.lock().map_err(|_| RegistryError::Poisoned)?;
        let Some(index) = guard
            .iter()
            .position(|device| device.device_id == device_id)
        else {
            return Ok(None);
        };
        if guard[index].revoked_at_ms.is_some() {
            return Ok(None);
        }
        if guard[index].activated_at_ms.is_some()
            || guard[index]
                .pairing_expires_at_ms
                .map_or(true, |expires_at| expires_at <= now_ms())
        {
            return Ok(None);
        }
        let stored_hash = guard[index]
            .pending_credential_hash_b64
            .as_deref()
            .and_then(decode_hash);
        let Some(stored_hash) = stored_hash else {
            return Err(RegistryError::Unreadable(
                "Stored pending device credential hash is malformed; refusing activation."
                    .to_string(),
            ));
        };
        if presented.ct_eq(&stored_hash).unwrap_u8() != 1 {
            return Ok(None);
        }

        let resume_credential = fresh_credential();
        let activated_at = now_ms();
        let mut next = guard.clone();
        next[index].name = sanitize_name(client_name.to_string());
        next[index].platform = Some(sanitize_platform(platform));
        next[index].pending_credential_hash_b64 = None;
        next[index].durable_credential_hash_b64 = Some(hash_credential(&resume_credential));
        next[index].activated_at_ms = Some(activated_at);
        next[index].last_seen_at_ms = Some(activated_at);
        next[index].last_transport = Some(sanitize_transport(transport));
        persist_registry(&self.path, &next)?;
        *guard = next;
        Ok(Some(PairingActivation {
            device: guard[index].metadata(),
            resume_credential,
        }))
    }

    pub fn authenticate_resume(
        &self,
        device_id: &str,
        resume_credential: &str,
        client_name: &str,
        platform: &str,
        transport: &str,
    ) -> Result<Option<DeviceMetadata>, RegistryError> {
        let presented = credential_digest(resume_credential);
        let mut guard = self.devices.lock().map_err(|_| RegistryError::Poisoned)?;
        let Some(index) = guard
            .iter()
            .position(|device| device.device_id == device_id)
        else {
            return Ok(None);
        };
        if guard[index].revoked_at_ms.is_some() || guard[index].activated_at_ms.is_none() {
            return Ok(None);
        }
        let stored_hash = guard[index]
            .durable_credential_hash_b64
            .as_deref()
            .and_then(decode_hash);
        let Some(stored_hash) = stored_hash else {
            return Err(RegistryError::Unreadable(
                "Stored durable device credential hash is malformed; refusing authentication."
                    .to_string(),
            ));
        };
        if presented.ct_eq(&stored_hash).unwrap_u8() != 1 {
            return Ok(None);
        }

        let mut next = guard.clone();
        next[index].name = sanitize_name(client_name.to_string());
        next[index].platform = Some(sanitize_platform(platform));
        next[index].last_seen_at_ms = Some(now_ms());
        next[index].last_transport = Some(sanitize_transport(transport));
        persist_registry(&self.path, &next)?;
        *guard = next;
        Ok(Some(guard[index].metadata()))
    }

    pub fn revoke(&self, device_id: &str) -> Result<bool, RegistryError> {
        let mut guard = self.devices.lock().map_err(|_| RegistryError::Poisoned)?;
        let Some(index) = guard
            .iter()
            .position(|device| device.device_id == device_id)
        else {
            return Ok(false);
        };
        if guard[index].revoked_at_ms.is_some() {
            return Ok(true);
        }
        let mut next = guard.clone();
        next[index].revoked_at_ms = Some(now_ms());
        persist_registry(&self.path, &next)?;
        *guard = next;
        Ok(true)
    }

    pub fn list(&self) -> Result<Vec<DeviceMetadata>, RegistryError> {
        let guard = self.devices.lock().map_err(|_| RegistryError::Poisoned)?;
        Ok(guard.iter().map(StoredDevice::metadata).collect())
    }

    pub fn is_revoked(&self, device_id: &str) -> Result<bool, RegistryError> {
        let guard = self.devices.lock().map_err(|_| RegistryError::Poisoned)?;
        Ok(guard
            .iter()
            .find(|device| device.device_id == device_id)
            .is_some_and(|device| device.revoked_at_ms.is_some()))
    }
}

#[derive(Debug)]
pub enum RegistryError {
    Io(String),
    Unreadable(String),
    Poisoned,
}

impl fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) | Self::Unreadable(message) => formatter.write_str(message),
            Self::Poisoned => formatter.write_str("Device registry lock is unavailable."),
        }
    }
}

impl std::error::Error for RegistryError {}

fn read_registry(path: &Path) -> Result<Vec<StoredDevice>, RegistryError> {
    let bytes = fs::read(path).map_err(|error| {
        RegistryError::Unreadable(format!(
            "Existing device registry at {} cannot be read: {error}.",
            path.display()
        ))
    })?;
    let file: RegistryFile = serde_json::from_slice(&bytes).map_err(|_| {
        RegistryError::Unreadable(format!(
            "Existing device registry at {} is malformed; refusing to overwrite it.",
            path.display()
        ))
    })?;
    if file.version != REGISTRY_VERSION {
        return Err(RegistryError::Unreadable(format!(
            "Unsupported device registry version {} at {}.",
            file.version,
            path.display()
        )));
    }
    for device in &file.devices {
        let pending_valid = device
            .pending_credential_hash_b64
            .as_deref()
            .map(|hash| decode_hash(hash).is_some())
            .unwrap_or(true);
        let durable_valid = device
            .durable_credential_hash_b64
            .as_deref()
            .map(|hash| decode_hash(hash).is_some())
            .unwrap_or(true);
        if !pending_valid || !durable_valid {
            return Err(RegistryError::Unreadable(
                "Device registry contains an invalid credential hash.".to_string(),
            ));
        }
        if device.activated_at_ms.is_some() != device.durable_credential_hash_b64.is_some() {
            return Err(RegistryError::Unreadable(
                "Device registry contains an inconsistent activation state.".to_string(),
            ));
        }
    }
    Ok(file.devices)
}

fn persist_registry(path: &Path, devices: &[StoredDevice]) -> Result<(), RegistryError> {
    let parent = path
        .parent()
        .ok_or_else(|| RegistryError::Io("Device registry path has no parent.".to_string()))?;
    fs::create_dir_all(parent).map_err(io_error)?;
    #[cfg(unix)]
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).map_err(io_error)?;
    let bytes = serde_json::to_vec_pretty(&RegistryFile {
        version: REGISTRY_VERSION,
        devices: devices.to_vec(),
    })
    .map_err(|error| RegistryError::Io(format!("Could not encode device registry: {error}")))?;
    let temporary = path.with_extension(format!("tmp-{}", Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary).map_err(io_error)?;
    file.write_all(&bytes).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    drop(file);
    fs::rename(&temporary, path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        io_error(error)
    })
}

fn sanitize_name(name: String) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        "Mobile device".to_string()
    } else {
        trimmed.chars().take(120).collect()
    }
}

fn sanitize_platform(platform: &str) -> String {
    platform.trim().chars().take(64).collect()
}

fn sanitize_transport(transport: &str) -> String {
    transport.trim().chars().take(32).collect()
}

fn sanitize_scopes(scopes: Vec<String>) -> Vec<String> {
    let mut sanitized = scopes
        .into_iter()
        .filter_map(|scope| {
            let scope: String = scope.trim().chars().take(64).collect();
            (!scope.is_empty()).then_some(scope)
        })
        .take(16)
        .collect::<Vec<_>>();
    sanitized.sort();
    sanitized.dedup();
    sanitized
}

fn fresh_credential() -> String {
    let bytes: [u8; 32] = rand::random();
    URL_SAFE_NO_PAD.encode(bytes)
}

fn credential_digest(credential: &str) -> [u8; 32] {
    Sha256::digest(credential.as_bytes()).into()
}

fn hash_credential(credential: &str) -> String {
    URL_SAFE_NO_PAD.encode(credential_digest(credential))
}

fn decode_hash(encoded: &str) -> Option<[u8; 32]> {
    URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

fn io_error(error: std::io::Error) -> RegistryError {
    RegistryError::Io(format!("Device registry storage failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("proofstack-{name}-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn pairing_secret_rotates_once_to_durable_resume_credential() {
        let root = temp_root("device-registry");
        let registry = DeviceRegistry::load(&root).unwrap();
        let issued = registry
            .issue_pairing_device(
                "Pending phone",
                vec!["remote.read".to_string(), "remote.write".to_string()],
            )
            .unwrap();
        assert!(issued.device.activated_at_ms.is_none());
        assert!(issued.expires_at_ms > issued.device.created_at_ms);

        let activation = registry
            .activate_pairing(
                &issued.device.device_id,
                &issued.pairing_credential,
                "Monish iPhone",
                "ios",
                "direct",
            )
            .unwrap()
            .unwrap();
        assert_ne!(activation.resume_credential, issued.pairing_credential);
        assert_eq!(activation.device.name, "Monish iPhone");
        assert_eq!(activation.device.platform.as_deref(), Some("ios"));
        assert_eq!(activation.device.last_transport.as_deref(), Some("direct"));
        assert!(activation.device.activated_at_ms.is_some());
        assert_eq!(
            activation.device.scopes,
            vec!["remote.read".to_string(), "remote.write".to_string()]
        );

        assert!(registry
            .activate_pairing(
                &issued.device.device_id,
                &issued.pairing_credential,
                "Replay",
                "ios",
                "direct",
            )
            .unwrap()
            .is_none());
        assert!(registry
            .authenticate_resume(
                &issued.device.device_id,
                &activation.resume_credential,
                "Monish iPhone",
                "ios",
                "direct",
            )
            .unwrap()
            .is_some());

        let raw =
            fs::read_to_string(root.join(REGISTRY_DIRECTORY).join(REGISTRY_FILENAME)).unwrap();
        assert!(!raw.contains(&issued.pairing_credential));
        assert!(!raw.contains(&activation.resume_credential));
        assert!(raw.contains("durableCredentialHashB64"));
        assert!(raw.contains("activatedAtMs"));

        registry.revoke(&issued.device.device_id).unwrap();
        assert!(registry
            .authenticate_resume(
                &issued.device.device_id,
                &activation.resume_credential,
                "Monish iPhone",
                "ios",
                "direct",
            )
            .unwrap()
            .is_none());
        assert!(registry.is_revoked(&issued.device.device_id).unwrap());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn expired_pending_pairing_is_rejected() {
        let root = temp_root("device-registry-expired");
        let registry = DeviceRegistry::load(&root).unwrap();
        let issued = registry
            .issue_pairing_device_with_ttl(
                "Expired",
                vec!["remote.read".to_string()],
                Duration::ZERO,
            )
            .unwrap();
        assert!(registry
            .activate_pairing(
                &issued.device.device_id,
                &issued.pairing_credential,
                "Phone",
                "ios",
                "direct",
            )
            .unwrap()
            .is_none());
        assert!(registry.list().unwrap()[0].activated_at_ms.is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_registry_is_not_overwritten() {
        let root = temp_root("device-registry-corrupt");
        let path = root.join(REGISTRY_DIRECTORY).join(REGISTRY_FILENAME);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"broken").unwrap();
        assert!(matches!(
            DeviceRegistry::load(&root),
            Err(RegistryError::Unreadable(_))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"broken");
        let _ = fs::remove_dir_all(root);
    }
}
