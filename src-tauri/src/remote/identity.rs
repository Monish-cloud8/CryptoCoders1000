//! Stable desktop X25519 identity for direct mobile connections.
//!
//! The identity lives in a mode-0600 app-data file. macOS may copy a leftover
//! data-protection Keychain item into that file once; the login Keychain is
//! never used, because its ACL dialog appears on every quit. An existing
//! identity that cannot be decoded or read is never replaced: silently
//! rotating this key would invalidate every pin.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use x25519_dalek::{PublicKey, StaticSecret};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

const IDENTITY_VERSION: u8 = 1;
const IDENTITY_DIRECTORY: &str = "remote";
const IDENTITY_FILENAME: &str = "desktop-identity-v1.json";
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "org.proofstack.remote.desktop-identity.v1";
#[cfg(target_os = "macos")]
const KEYCHAIN_ACCOUNT: &str = "proofstack-desktop-x25519";

#[derive(Clone)]
pub struct DesktopIdentity {
    secret_key: [u8; 32],
    public_key: [u8; 32],
}

impl fmt::Debug for DesktopIdentity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DesktopIdentity")
            .field("public_key", &self.public_key_b64())
            .field("fingerprint", &self.fingerprint())
            .finish_non_exhaustive()
    }
}

impl DesktopIdentity {
    pub fn load_or_create(app_data_dir: &Path) -> Result<Self, IdentityError> {
        let path = identity_path(app_data_dir);
        if path.exists() {
            return load_fallback(&path);
        }

        #[cfg(target_os = "macos")]
        if let Some(identity) = import_protected_identity()? {
            persist_fallback(&path, &identity)?;
            return Ok(identity);
        }

        let identity = Self::generate();
        persist_fallback(&path, &identity)?;
        Ok(identity)
    }

    pub fn from_secret(secret_key: [u8; 32]) -> Result<Self, IdentityError> {
        let secret = StaticSecret::from(secret_key);
        let public = PublicKey::from(&secret);
        Ok(Self {
            secret_key,
            public_key: public.to_bytes(),
        })
    }

    pub fn public_key(&self) -> [u8; 32] {
        self.public_key
    }

    pub fn public_key_b64(&self) -> String {
        BASE64.encode(self.public_key)
    }

    pub fn fingerprint(&self) -> String {
        let digest = Sha256::digest(self.public_key);
        hex_lower(&digest)
    }

    pub(crate) fn shared_secret(&self, peer_public_key: [u8; 32]) -> [u8; 32] {
        let secret = StaticSecret::from(self.secret_key);
        secret
            .diffie_hellman(&PublicKey::from(peer_public_key))
            .to_bytes()
    }

    fn generate() -> Self {
        let secret_key: [u8; 32] = rand::random();
        Self::from_secret(secret_key).expect("32-byte X25519 secret is always valid")
    }
}

#[derive(Debug)]
pub enum IdentityError {
    Io(String),
    Unreadable(String),
    SecureStoreUnavailable(String),
}

impl fmt::Display for IdentityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message)
            | Self::Unreadable(message)
            | Self::SecureStoreUnavailable(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for IdentityError {}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IdentityFile {
    version: u8,
    secret_key_b64: String,
}

fn identity_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir
        .join(IDENTITY_DIRECTORY)
        .join(IDENTITY_FILENAME)
}

fn load_fallback(path: &Path) -> Result<DesktopIdentity, IdentityError> {
    let bytes = fs::read(path).map_err(|error| {
        IdentityError::Unreadable(format!(
            "Existing desktop identity at {} cannot be read: {error}. Refusing to regenerate it.",
            path.display()
        ))
    })?;
    let stored: IdentityFile = serde_json::from_slice(&bytes).map_err(|_| {
        IdentityError::Unreadable(format!(
            "Existing desktop identity at {} is malformed. Refusing to regenerate it.",
            path.display()
        ))
    })?;
    if stored.version != IDENTITY_VERSION {
        return Err(IdentityError::Unreadable(format!(
            "Unsupported desktop identity version {} at {}.",
            stored.version,
            path.display()
        )));
    }
    let decoded = BASE64.decode(stored.secret_key_b64).map_err(|_| {
        IdentityError::Unreadable(format!(
            "Existing desktop identity at {} has invalid key data. Refusing to regenerate it.",
            path.display()
        ))
    })?;
    let secret_key: [u8; 32] = decoded.try_into().map_err(|_| {
        IdentityError::Unreadable(format!(
            "Existing desktop identity at {} has the wrong key length. Refusing to regenerate it.",
            path.display()
        ))
    })?;
    DesktopIdentity::from_secret(secret_key)
}

fn persist_fallback(path: &Path, identity: &DesktopIdentity) -> Result<(), IdentityError> {
    let parent = path.parent().ok_or_else(|| {
        IdentityError::Io("Desktop identity path has no parent directory.".to_string())
    })?;
    fs::create_dir_all(parent).map_err(io_error)?;
    #[cfg(unix)]
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700)).map_err(io_error)?;

    let payload = serde_json::to_vec(&IdentityFile {
        version: IDENTITY_VERSION,
        secret_key_b64: BASE64.encode(identity.secret_key),
    })
    .map_err(|error| IdentityError::Io(format!("Could not encode desktop identity: {error}")))?;

    let temporary = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&temporary).map_err(io_error)?;
    file.write_all(&payload).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    drop(file);

    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(_error) if path.exists() => {
            let _ = fs::remove_file(&temporary);
            load_fallback(path).map(|_| ())
        }
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(io_error(error))
        }
    }
}

fn io_error(error: std::io::Error) -> IdentityError {
    IdentityError::Io(format!("Desktop identity storage failed: {error}"))
}

#[cfg(target_os = "macos")]
fn import_protected_identity() -> Result<Option<DesktopIdentity>, IdentityError> {
    match crate::credentials::macos_read_generic_password(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT) {
        Ok(Some(bytes)) => {
            let secret: [u8; 32] = bytes.try_into().map_err(|_| {
                IdentityError::Unreadable(
                    "The existing FlagForge AI desktop identity in macOS Keychain has an invalid length; refusing to regenerate it."
                        .to_string(),
                )
            })?;
            DesktopIdentity::from_secret(secret).map(Some)
        }
        Ok(None) => Ok(None),
        Err(_) => Ok(None),
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 0x0f) as usize] as char);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("proofstack-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn public_key_and_fingerprint_are_stable() {
        let identity = DesktopIdentity::from_secret([7; 32]).unwrap();
        assert_eq!(
            identity.public_key_b64(),
            DesktopIdentity::from_secret([7; 32])
                .unwrap()
                .public_key_b64()
        );
        assert_eq!(identity.fingerprint().len(), 64);
        assert!(!format!("{identity:?}").contains(&BASE64.encode([7; 32])));
    }

    #[test]
    fn fallback_reuses_the_same_identity() {
        let root = temp_root("identity-reuse");
        let first = DesktopIdentity::load_or_create(&root).unwrap();
        let second = DesktopIdentity::load_or_create(&root).unwrap();
        assert_eq!(first.public_key(), second.public_key());
        assert!(identity_path(&root).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn malformed_existing_identity_is_never_regenerated() {
        let root = temp_root("identity-malformed");
        let path = identity_path(&root);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"not-json").unwrap();
        let error = load_or_create_fallback_for_test(&root).unwrap_err();
        assert!(matches!(error, IdentityError::Unreadable(_)));
        assert_eq!(fs::read(&path).unwrap(), b"not-json");
        let _ = fs::remove_dir_all(root);
    }

    fn load_or_create_fallback_for_test(root: &Path) -> Result<DesktopIdentity, IdentityError> {
        let path = identity_path(root);
        if path.exists() {
            load_fallback(&path)
        } else {
            let identity = DesktopIdentity::generate();
            persist_fallback(&path, &identity)?;
            Ok(identity)
        }
    }
}
