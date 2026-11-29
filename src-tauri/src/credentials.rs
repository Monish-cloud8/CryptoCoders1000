//! The provider-credential boundary.
//!
//! No secret ever reaches `workspace.json`, an agent event, a log line or the
//! React renderer. macOS stores all credentials in one encrypted vault under
//! Application Support; Windows uses the per-user Credential Manager; other
//! platforms stay unavailable rather than falling back to plain text.
//!
//! The macOS login Keychain is never used. Its ACL is bound to the binary
//! CDHash, so every quit/rebuild asked the user to click Allow. Secrets live
//! in a ChaCha20-Poly1305 file (`credentials/vault.v1`) with a 0600 wrapping
//! key. A leftover data-protection Keychain item is copied once, silently.

#[cfg(target_os = "macos")]
use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Key, Nonce,
};
#[cfg(target_os = "macos")]
use security_framework::passwords::{
    delete_generic_password_options, generic_password, PasswordOptions,
};
use serde::{Deserialize, Serialize};
#[cfg(target_os = "macos")]
use std::collections::HashMap;
#[cfg(target_os = "macos")]
use std::fs::{self, OpenOptions};
#[cfg(target_os = "macos")]
use std::io::Write;
#[cfg(all(target_os = "macos", unix))]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "windows")]
use std::ptr::null_mut;
#[cfg(target_os = "macos")]
use std::sync::{Mutex, OnceLock};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Foundation::{GetLastError, ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND};
#[cfg(target_os = "windows")]
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

/// Everything the renderer is ever allowed to know about a stored credential.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CredentialStatus {
    pub provider_id: String,
    pub configured: bool,
    pub enabled: bool,
    /// `unconfigured`, `stored`, or `unavailable`. Never a network result: no
    /// validation request is made in this milestone.
    pub validation_status: String,
    pub provider_availability: String,
    /// Only ever the last four characters, and only when a key is stored.
    pub last_four_characters: Option<String>,
    /// Redacted before it gets here.
    pub error_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialError {
    StoreUnavailable(String),
    InvalidSecret(String),
}

impl CredentialError {
    pub fn message(&self) -> String {
        match self {
            CredentialError::StoreUnavailable(reason) | CredentialError::InvalidSecret(reason) => {
                reason.clone()
            }
        }
    }
}

/// Narrow enough that each platform's secure credential implementation is a drop-in.
pub trait CredentialStore: Send + Sync {
    fn is_available(&self) -> bool;
    fn status(&self, provider_id: &str) -> CredentialStatus;
    fn read(&self, provider_id: &str) -> Result<Option<String>, CredentialError>;
    fn save(&self, provider_id: &str, secret: &str) -> Result<CredentialStatus, CredentialError>;
    fn remove(&self, provider_id: &str) -> Result<CredentialStatus, CredentialError>;
}

/// Refuses every write. Reading is safe because nothing is ever stored.
#[cfg(test)]
pub struct DisabledCredentialStore;

#[cfg(test)]
const UNAVAILABLE: &str =
    "Secure credential storage is not enabled in this build, so FlagForge AI will not store API keys. It never falls back to plain-text storage.";

#[cfg(test)]
impl CredentialStore for DisabledCredentialStore {
    fn is_available(&self) -> bool {
        false
    }

    fn status(&self, provider_id: &str) -> CredentialStatus {
        CredentialStatus {
            provider_id: provider_id.to_string(),
            configured: false,
            enabled: false,
            validation_status: "unavailable".to_string(),
            provider_availability: "credentialStoreUnavailable".to_string(),
            last_four_characters: None,
            error_summary: Some(UNAVAILABLE.to_string()),
        }
    }

    fn read(&self, _provider_id: &str) -> Result<Option<String>, CredentialError> {
        Ok(None)
    }

    fn save(&self, _provider_id: &str, _secret: &str) -> Result<CredentialStatus, CredentialError> {
        Err(CredentialError::StoreUnavailable(UNAVAILABLE.to_string()))
    }

    fn remove(&self, provider_id: &str) -> Result<CredentialStatus, CredentialError> {
        // Nothing was ever stored, so removal is a no-op rather than an error.
        Ok(self.status(provider_id))
    }
}

/// Native secure store used by Model Providers.
pub struct MacOsKeychainCredentialStore;

const KEYCHAIN_ACCOUNT: &str = "proofstack";
#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE_PREFIX: &str = "com.proofstack.provider.";
const KEYCHAIN_VAULT_SERVICE: &str = "com.proofstack.credentials";
/// Team ID + bundle id. Must match `keychain-access-groups` in Entitlements.plist.
/// Used only for a silent one-time import of leftovers from the previous store.
#[cfg(target_os = "macos")]
pub(crate) const KEYCHAIN_ACCESS_GROUP: &str = "C5L6LJRBL7.com.proofstack.desktop";
#[cfg(target_os = "macos")]
const ERR_SEC_MISSING_ENTITLEMENT: i32 = -34018;
#[cfg(target_os = "macos")]
const VAULT_DIR: &str = "credentials";
#[cfg(target_os = "macos")]
const VAULT_FILE: &str = "vault.v1";
#[cfg(target_os = "macos")]
const VAULT_KEY_FILE: &str = "vault.key";
#[cfg(target_os = "macos")]
const VAULT_NONCE_LEN: usize = 12;
#[cfg(target_os = "macos")]
const KEYCHAIN_UNAVAILABLE: &str =
    "FlagForge AI could not open its credential vault, so it will not store API keys.";
#[cfg(target_os = "windows")]
const KEYCHAIN_UNAVAILABLE: &str =
    "Windows Credential Manager is unavailable, so FlagForge AI will not store API keys.";
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const KEYCHAIN_UNAVAILABLE: &str = "Secure credential storage is not available on this platform, so FlagForge AI will not store API keys.";
#[cfg(target_os = "macos")]
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
/// Maximum secret payload accepted by the active native credential backend.
/// Windows Credential Manager caps a generic credential blob at 5 * 512 bytes;
/// macOS has room for the larger provider and OAuth values used historically.
#[cfg(target_os = "windows")]
pub const MAX_CREDENTIAL_BYTES: usize = 2560;
#[cfg(not(target_os = "windows"))]
pub const MAX_CREDENTIAL_BYTES: usize = 4096;

#[cfg(target_os = "macos")]
#[derive(Default)]
struct VaultCache {
    loaded: bool,
    values: Option<HashMap<String, String>>,
    error: Option<String>,
}

#[cfg(target_os = "macos")]
fn vault_cache() -> &'static Mutex<VaultCache> {
    static CACHE: OnceLock<Mutex<VaultCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(VaultCache::default()))
}

/// One Keychain read at a time. The cache lock is not held while that read
/// runs, so two startup callers would otherwise both miss the cache, and
/// whichever finished with an error would hide the one that found the vault.
#[cfg(target_os = "macos")]
fn vault_read_gate() -> &'static Mutex<()> {
    static GATE: OnceLock<Mutex<()>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(()))
}

#[cfg(target_os = "macos")]
fn credential_state_root() -> &'static Mutex<Option<PathBuf>> {
    static ROOT: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    ROOT.get_or_init(|| Mutex::new(None))
}

/// Application Support root used by the encrypted vault. Published from setup
/// so tests can point at a temporary directory.
#[cfg(target_os = "macos")]
pub fn publish_root(root: &Path) {
    if let Ok(mut slot) = credential_state_root().lock() {
        *slot = Some(root.to_path_buf());
    }
    if let Ok(mut cache) = vault_cache().lock() {
        *cache = VaultCache::default();
    }
}

#[cfg(not(target_os = "macos"))]
pub fn publish_root(_root: &std::path::Path) {}

#[cfg(target_os = "macos")]
fn credential_root() -> Result<PathBuf, CredentialError> {
    if let Ok(slot) = credential_state_root().lock() {
        if let Some(root) = slot.clone() {
            return Ok(root);
        }
    }
    #[cfg(test)]
    {
        return Ok(test_credential_root());
    }
    #[cfg(not(test))]
    {
        let home = std::env::var_os("HOME")
            .ok_or_else(|| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
        Ok(PathBuf::from(home).join("Library/Application Support/com.proofstack.desktop"))
    }
}

#[cfg(all(target_os = "macos", test))]
fn test_credential_root() -> PathBuf {
    static TEST_ROOT: OnceLock<PathBuf> = OnceLock::new();
    TEST_ROOT
        .get_or_init(|| {
            let root =
                std::env::temp_dir().join(format!("proofstack-cred-test-{}", std::process::id()));
            let _ = fs::create_dir_all(&root);
            root
        })
        .clone()
}

#[cfg(target_os = "macos")]
fn vault_dir(root: &Path) -> PathBuf {
    root.join(VAULT_DIR)
}

#[cfg(target_os = "macos")]
fn vault_path(root: &Path) -> PathBuf {
    vault_dir(root).join(VAULT_FILE)
}

#[cfg(target_os = "macos")]
fn vault_key_path(root: &Path) -> PathBuf {
    vault_dir(root).join(VAULT_KEY_FILE)
}

#[cfg(target_os = "macos")]
fn persist_exclusive(path: &Path, bytes: &[u8]) -> Result<(), CredentialError> {
    let parent = path
        .parent()
        .ok_or_else(|| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    fs::create_dir_all(parent)
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    #[cfg(unix)]
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;

    let temporary = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options
        .open(&temporary)
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    file.write_all(bytes)
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    file.sync_all()
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    drop(file);
    fs::rename(&temporary, path).map_err(|_| {
        let _ = fs::remove_file(&temporary);
        CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string())
    })
}

#[cfg(target_os = "macos")]
fn wrapping_key(root: &Path) -> Result<[u8; 32], CredentialError> {
    let path = vault_key_path(root);
    if path.exists() {
        let bytes = fs::read(&path)
            .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
        return bytes.try_into().map_err(|_| {
            CredentialError::StoreUnavailable("The credential vault key is unreadable.".to_string())
        });
    }
    let key: [u8; 32] = rand::random();
    persist_exclusive(&path, &key)?;
    Ok(key)
}

#[cfg(target_os = "macos")]
fn seal_vault(root: &Path, plaintext: &[u8]) -> Result<(), CredentialError> {
    let key = wrapping_key(root)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    let nonce_bytes: [u8; VAULT_NONCE_LEN] = rand::random();
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce_bytes), plaintext)
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    let mut packed = Vec::with_capacity(VAULT_NONCE_LEN + ciphertext.len());
    packed.extend_from_slice(&nonce_bytes);
    packed.extend_from_slice(&ciphertext);
    persist_exclusive(&vault_path(root), &packed)
}

#[cfg(target_os = "macos")]
fn open_vault_file(root: &Path) -> Result<Option<Vec<u8>>, CredentialError> {
    let path = vault_path(root);
    if !path.exists() {
        return Ok(None);
    }
    let packed = fs::read(&path)
        .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
    if packed.len() <= VAULT_NONCE_LEN {
        return Err(CredentialError::StoreUnavailable(
            "The stored credential vault is unreadable.".to_string(),
        ));
    }
    let key = wrapping_key(root)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&key));
    cipher
        .decrypt(
            Nonce::from_slice(&packed[..VAULT_NONCE_LEN]),
            &packed[VAULT_NONCE_LEN..],
        )
        .map(Some)
        .map_err(|_| {
            CredentialError::StoreUnavailable(
                "The stored credential vault is unreadable.".to_string(),
            )
        })
}

#[cfg(target_os = "macos")]
fn protected_password_options(service: &str, account: &str) -> PasswordOptions {
    let mut options = PasswordOptions::new_generic_password(service, account);
    options.use_protected_keychain();
    options.set_access_group(KEYCHAIN_ACCESS_GROUP);
    options.set_access_synchronized(Some(false));
    options.set_label("FlagForge AI");
    options
}

#[cfg(target_os = "macos")]
fn is_missing_item(code: i32) -> bool {
    code == ERR_SEC_ITEM_NOT_FOUND
}

#[cfg(target_os = "macos")]
fn data_protection_keychain_unavailable(code: i32) -> bool {
    code == ERR_SEC_MISSING_ENTITLEMENT
}

/// Silent data-protection Keychain read. Never touches the login Keychain, so
/// it cannot present the Allow sheet. Missing items and unsigned builds are
/// both treated as absence.
#[cfg(target_os = "macos")]
pub(crate) fn macos_read_generic_password(
    service: &str,
    account: &str,
) -> Result<Option<Vec<u8>>, CredentialError> {
    match generic_password(protected_password_options(service, account)) {
        Ok(data) => Ok(Some(data)),
        Err(error)
            if is_missing_item(error.code())
                || data_protection_keychain_unavailable(error.code()) =>
        {
            Ok(None)
        }
        Err(_) => Ok(None),
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn macos_delete_generic_password(
    service: &str,
    account: &str,
) -> Result<(), CredentialError> {
    match delete_generic_password_options(protected_password_options(service, account)) {
        Ok(()) => Ok(()),
        Err(error)
            if is_missing_item(error.code())
                || data_protection_keychain_unavailable(error.code()) =>
        {
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

impl MacOsKeychainCredentialStore {
    fn available() -> bool {
        #[cfg(target_os = "windows")]
        {
            // CredReadW is a non-prompting availability probe. A missing
            // target is healthy; an unavailable credential set is not.
            return Self::read_windows("availability.probe").is_ok();
        }
        #[cfg(target_os = "macos")]
        {
            return true;
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        false
    }

    #[cfg(target_os = "macos")]
    fn service(provider_id: &str) -> String {
        format!("{KEYCHAIN_SERVICE_PREFIX}{provider_id}")
    }

    fn last_four(secret: &str) -> Option<String> {
        let chars: Vec<char> = secret.chars().rev().take(4).collect();
        if chars.is_empty() {
            None
        } else {
            Some(chars.into_iter().rev().collect())
        }
    }

    #[cfg(target_os = "windows")]
    fn windows_target(provider_id: &str) -> Result<Vec<u16>, CredentialError> {
        if provider_id.is_empty()
            || provider_id.chars().count() > 256
            || provider_id
                .chars()
                .any(|character| character.is_control() || matches!(character, '/' | '\\' | '\0'))
        {
            return Err(CredentialError::StoreUnavailable(
                "The credential identifier is invalid.".to_string(),
            ));
        }

        let target = format!("{KEYCHAIN_VAULT_SERVICE}/{KEYCHAIN_ACCOUNT}/{provider_id}");
        let mut wide: Vec<u16> = target.encode_utf16().collect();
        wide.push(0);
        Ok(wide)
    }

    #[cfg(target_os = "windows")]
    fn read_windows(provider_id: &str) -> Result<Option<String>, CredentialError> {
        let target = Self::windows_target(provider_id)?;
        let mut credential: *mut CREDENTIALW = null_mut();
        let result = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };

        if result == 0 {
            let error = unsafe { GetLastError() };
            if error == ERROR_NOT_FOUND || error == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            return Err(CredentialError::StoreUnavailable(
                "Windows Credential Manager could not read the stored credential.".to_string(),
            ));
        }

        if credential.is_null() {
            return Err(CredentialError::StoreUnavailable(
                "Windows Credential Manager returned an empty credential.".to_string(),
            ));
        }

        let result = unsafe {
            let credential = &*credential;
            let size = credential.CredentialBlobSize as usize;
            if size == 0 {
                Ok(None)
            } else if credential.CredentialBlob.is_null() || size > MAX_CREDENTIAL_BYTES {
                Err(CredentialError::StoreUnavailable(
                    "The stored Windows credential is unreadable.".to_string(),
                ))
            } else {
                let bytes = std::slice::from_raw_parts(credential.CredentialBlob, size);
                String::from_utf8(bytes.to_vec()).map(Some).map_err(|_| {
                    CredentialError::StoreUnavailable(
                        "The stored Windows credential is unreadable.".to_string(),
                    )
                })
            }
        };
        unsafe {
            CredFree(credential.cast());
        }
        result
    }

    #[cfg(target_os = "windows")]
    fn write_windows(provider_id: &str, secret: &str) -> Result<(), CredentialError> {
        let target = Self::windows_target(provider_id)?;
        let bytes = secret.as_bytes();
        if bytes.len() > MAX_CREDENTIAL_BYTES {
            return Err(CredentialError::InvalidSecret(
                format!(
                    "API key must be non-empty, at most {MAX_CREDENTIAL_BYTES} bytes, and contain no control characters."
                ),
            ));
        }

        let mut credential = CREDENTIALW::default();
        credential.Type = CRED_TYPE_GENERIC;
        credential.TargetName = target.as_ptr() as *mut u16;
        credential.CredentialBlob = bytes.as_ptr() as *mut u8;
        credential.CredentialBlobSize = bytes.len() as u32;
        // Persist across app restarts in this user's local Windows credential
        // set. The API keeps the blob protected by Windows Credential Manager.
        credential.Persist = CRED_PERSIST_LOCAL_MACHINE;

        if unsafe { CredWriteW(&credential, 0) } == 0 {
            return Err(CredentialError::StoreUnavailable(
                KEYCHAIN_UNAVAILABLE.to_string(),
            ));
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn remove_windows(provider_id: &str) -> Result<(), CredentialError> {
        let target = Self::windows_target(provider_id)?;
        if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } != 0 {
            return Ok(());
        }

        let error = unsafe { GetLastError() };
        if error == ERROR_NOT_FOUND || error == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        Err(CredentialError::StoreUnavailable(
            "Windows Credential Manager rejected removal of the credential.".to_string(),
        ))
    }

    #[cfg(target_os = "macos")]
    fn read_vault_from_disk() -> Result<Option<HashMap<String, String>>, CredentialError> {
        let root = credential_root()?;
        if let Some(data) = open_vault_file(&root)? {
            return Self::decode_vault(&data);
        }
        // One silent import of a leftover data-protection item. Login Keychain
        // is never consulted, so this cannot present an Allow sheet.
        match macos_read_generic_password(KEYCHAIN_VAULT_SERVICE, KEYCHAIN_ACCOUNT)? {
            Some(data) => {
                let values = Self::decode_vault(&data)?;
                if let Some(map) = &values {
                    let encoded = serde_json::to_vec(map).map_err(|_| {
                        CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string())
                    })?;
                    let _ = seal_vault(&root, &encoded);
                }
                Ok(values)
            }
            None => Ok(None),
        }
    }

    #[cfg(target_os = "macos")]
    fn decode_vault(data: &[u8]) -> Result<Option<HashMap<String, String>>, CredentialError> {
        serde_json::from_slice(data).map(Some).map_err(|_| {
            CredentialError::StoreUnavailable(
                "The stored macOS credential vault is unreadable.".to_string(),
            )
        })
    }

    #[cfg(target_os = "macos")]
    fn vault(&self) -> Result<Option<HashMap<String, String>>, CredentialError> {
        {
            let cache = vault_cache()
                .lock()
                .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
            if cache.loaded {
                if let Some(reason) = &cache.error {
                    return Err(CredentialError::StoreUnavailable(reason.clone()));
                }
                return Ok(cache.values.clone());
            }
        }
        // The cache lock must be released before the vault file (or a one-time
        // Keychain import) is read. Startup calls this from the WebView's main
        // thread and from the relay task together; the gate keeps that pair of
        // callers from publishing two different answers.
        let _read = vault_read_gate()
            .lock()
            .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
        {
            let cache = vault_cache()
                .lock()
                .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
            if cache.loaded {
                if let Some(reason) = &cache.error {
                    return Err(CredentialError::StoreUnavailable(reason.clone()));
                }
                return Ok(cache.values.clone());
            }
        }
        let outcome = Self::read_vault_from_disk();
        let mut cache = vault_cache()
            .lock()
            .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
        if cache.loaded {
            if let Some(reason) = &cache.error {
                return Err(CredentialError::StoreUnavailable(reason.clone()));
            }
            return Ok(cache.values.clone());
        }
        match outcome {
            Ok(values) => {
                cache.loaded = true;
                cache.values = values.clone();
                Ok(values)
            }
            Err(error) => {
                // A denied/unavailable vault must not cause one prompt per
                // connected provider. Remember the failure for this process.
                cache.loaded = true;
                cache.error = Some(error.message());
                Err(error)
            }
        }
    }

    #[cfg(target_os = "macos")]
    fn write_vault(&self, values: &HashMap<String, String>) -> Result<(), CredentialError> {
        let mut cache = vault_cache()
            .lock()
            .map_err(|_| CredentialError::StoreUnavailable(KEYCHAIN_UNAVAILABLE.to_string()))?;
        let mut merged = cache.values.clone().unwrap_or_default();
        merged.extend(
            values
                .iter()
                .map(|(key, value)| (key.clone(), value.clone())),
        );

        if cache.values.as_ref() == Some(&merged) {
            return Ok(());
        }

        let data = serde_json::to_vec(&merged).map_err(|_| {
            CredentialError::StoreUnavailable(
                "The credential vault could not be encoded.".to_string(),
            )
        })?;
        seal_vault(&credential_root()?, &data)?;
        cache.loaded = true;
        cache.values = Some(merged);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn read_legacy(&self, provider_id: &str) -> Result<Option<String>, CredentialError> {
        match macos_read_generic_password(&Self::service(provider_id), KEYCHAIN_ACCOUNT)? {
            Some(secret) => String::from_utf8(secret).map(Some).map_err(|_| {
                CredentialError::StoreUnavailable(
                    "The stored macOS Keychain credential is unreadable.".to_string(),
                )
            }),
            None => Ok(None),
        }
    }

    /// Reads the startup-safe credential entry without migrating leftover
    /// per-provider items. On macOS this is the encrypted vault, so opening the
    /// app never walks old Keychain entries. Windows reads Credential Manager.
    pub fn read_vault_only(&self, provider_id: &str) -> Result<Option<String>, CredentialError> {
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = provider_id;
            return Err(CredentialError::StoreUnavailable(
                KEYCHAIN_UNAVAILABLE.to_string(),
            ));
        }
        #[cfg(target_os = "windows")]
        return Self::read_windows(provider_id);
        #[cfg(target_os = "macos")]
        Ok(self
            .vault()?
            .and_then(|values| values.get(provider_id).cloned())
            .filter(|secret| !secret.is_empty()))
    }
}

impl CredentialStore for MacOsKeychainCredentialStore {
    fn is_available(&self) -> bool {
        Self::available()
    }

    fn status(&self, provider_id: &str) -> CredentialStatus {
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        return CredentialStatus {
            provider_id: provider_id.to_string(),
            configured: false,
            enabled: false,
            validation_status: "unavailable".to_string(),
            provider_availability: "credentialStoreUnavailable".to_string(),
            last_four_characters: None,
            error_summary: Some(KEYCHAIN_UNAVAILABLE.to_string()),
        };

        #[cfg(target_os = "windows")]
        match Self::read_windows(provider_id) {
            Ok(Some(secret)) if !secret.is_empty() => CredentialStatus {
                provider_id: provider_id.to_string(),
                configured: true,
                enabled: true,
                validation_status: "stored".to_string(),
                provider_availability: "credentialStoreAvailable".to_string(),
                last_four_characters: Self::last_four(&secret),
                error_summary: None,
            },
            Ok(_) => CredentialStatus {
                provider_id: provider_id.to_string(),
                configured: false,
                enabled: true,
                validation_status: "unconfigured".to_string(),
                provider_availability: "credentialStoreAvailable".to_string(),
                last_four_characters: None,
                error_summary: None,
            },
            Err(error) => CredentialStatus {
                provider_id: provider_id.to_string(),
                configured: false,
                enabled: false,
                validation_status: "unavailable".to_string(),
                provider_availability: "credentialStoreUnavailable".to_string(),
                last_four_characters: None,
                error_summary: Some(error.message()),
            },
        }

        #[cfg(target_os = "macos")]
        match self.vault() {
            Ok(Some(vault))
                if vault
                    .get(provider_id)
                    .is_some_and(|secret| !secret.is_empty()) =>
            {
                let secret = vault.get(provider_id).expect("checked above");
                CredentialStatus {
                    provider_id: provider_id.to_string(),
                    configured: true,
                    enabled: true,
                    validation_status: "stored".to_string(),
                    provider_availability: "credentialStoreAvailable".to_string(),
                    last_four_characters: Self::last_four(secret),
                    error_summary: None,
                }
            }
            Ok(_) => CredentialStatus {
                provider_id: provider_id.to_string(),
                configured: false,
                enabled: true,
                validation_status: "unconfigured".to_string(),
                provider_availability: "credentialStoreAvailable".to_string(),
                last_four_characters: None,
                error_summary: None,
            },
            Err(error) => CredentialStatus {
                provider_id: provider_id.to_string(),
                configured: false,
                enabled: false,
                validation_status: "unavailable".to_string(),
                provider_availability: "credentialStoreUnavailable".to_string(),
                last_four_characters: None,
                error_summary: Some(error.message()),
            },
        }
    }

    fn read(&self, provider_id: &str) -> Result<Option<String>, CredentialError> {
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = provider_id;
            return Err(CredentialError::StoreUnavailable(
                KEYCHAIN_UNAVAILABLE.to_string(),
            ));
        }
        #[cfg(target_os = "windows")]
        return Self::read_windows(provider_id);
        #[cfg(target_os = "macos")]
        {
            let vault = self.vault()?;
            if let Some(values) = &vault {
                if let Some(secret) = values.get(provider_id) {
                    return Ok((!secret.is_empty()).then(|| secret.clone()));
                }
            }

            // A leftover data-protection item is copied only when a launch
            // actually needs it. Login Keychain is never consulted.
            let legacy_id = provider_id
                .strip_suffix(".client-secret")
                .unwrap_or(provider_id);
            let Some(secret) = self.read_legacy(legacy_id)? else {
                return Ok(None);
            };
            let mut values = vault.unwrap_or_default();
            values.insert(provider_id.to_string(), secret.clone());
            if self.write_vault(&values).is_ok() {
                let _ = macos_delete_generic_password(&Self::service(legacy_id), KEYCHAIN_ACCOUNT);
            }
            Ok(Some(secret))
        }
    }

    fn save(&self, provider_id: &str, secret: &str) -> Result<CredentialStatus, CredentialError> {
        let secret = secret.trim();
        if secret.is_empty()
            || secret.len() > MAX_CREDENTIAL_BYTES
            || secret.chars().any(char::is_control)
        {
            return Err(CredentialError::InvalidSecret(
                format!(
                    "API key must be non-empty, at most {MAX_CREDENTIAL_BYTES} bytes, and contain no control characters."
                ),
            ));
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        return Err(CredentialError::StoreUnavailable(
            KEYCHAIN_UNAVAILABLE.to_string(),
        ));
        #[cfg(target_os = "windows")]
        Self::write_windows(provider_id, secret)?;
        #[cfg(target_os = "macos")]
        {
            let mut values = self.vault()?.unwrap_or_default();
            values.insert(provider_id.to_string(), secret.to_string());
            self.write_vault(&values)?;
        }
        Ok(self.status(provider_id))
    }

    fn remove(&self, provider_id: &str) -> Result<CredentialStatus, CredentialError> {
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            return Err(CredentialError::StoreUnavailable(
                KEYCHAIN_UNAVAILABLE.to_string(),
            ));
        }
        #[cfg(target_os = "windows")]
        Self::remove_windows(provider_id)?;
        #[cfg(target_os = "macos")]
        {
            match self.vault()? {
                Some(mut values) => {
                    // An empty value is a tombstone: it prevents a legacy
                    // item from reappearing after the user removes a secret.
                    values.insert(provider_id.to_string(), String::new());
                    self.write_vault(&values)?;
                }
                None => {
                    if self.read_legacy(provider_id)?.is_none() {
                        return Ok(self.status(provider_id));
                    }
                    macos_delete_generic_password(&Self::service(provider_id), KEYCHAIN_ACCOUNT)
                        .map_err(|_| {
                            CredentialError::StoreUnavailable(
                                "macOS Keychain rejected removal of the API key.".to_string(),
                            )
                        })?;
                }
            }
        }
        Ok(self.status(provider_id))
    }
}

#[cfg(test)]
pub fn save_legacy_for_test(provider_id: &str, secret: &str) -> Result<(), CredentialError> {
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = (provider_id, secret);
        return Err(CredentialError::StoreUnavailable(
            KEYCHAIN_UNAVAILABLE.to_string(),
        ));
    }
    #[cfg(target_os = "windows")]
    return MacOsKeychainCredentialStore
        .save(provider_id, secret)
        .map(|_| ());
    #[cfg(target_os = "macos")]
    MacOsKeychainCredentialStore
        .save(provider_id, secret)
        .map(|_| ())
}

/// Prefixes that mark a word as a secret regardless of its shape.
const SECRET_PREFIXES: &[&str] = &[
    "sk-",
    "sk_",
    "pk-",
    "pk_",
    "rk_",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "aws_",
    "akia",
    "asia",
    "bearer",
    "basic",
];

const SECRET_KEYS: &[&str] = &[
    "authorization",
    "api-key",
    "api_key",
    "apikey",
    "x-api-key",
    "token",
    "secret",
    "password",
];

/// Whether a word is a filesystem path rather than an opaque blob.
///
/// The blob heuristic below measures a word with its separators stripped, so
/// `/Users/me/.proofstack/swarm/demo/boards/scout-1/findings.md` collapses into
/// one 40-character run containing a digit and reads as a key. Every board path
/// a squad agent is asked to name looks like that — the handle alone supplies
/// the digit — so without this the teammate told to open the file receives
/// `[redacted]` instead of the path, and the boards feature quietly does
/// nothing.
///
/// Deliberately narrow: a rooted prefix, or a trailing short extension. A
/// slash-separated base64 key such as an AWS secret access key has neither and
/// is still redacted.
fn looks_like_path(word: &str) -> bool {
    if word.starts_with('/')
        || word.starts_with("./")
        || word.starts_with("../")
        || word.starts_with("~/")
        || word.starts_with('\\')
    {
        return true;
    }
    if let [drive, b':', b'\\', ..] = word.as_bytes() {
        if drive.is_ascii_alphabetic() {
            return true;
        }
    }
    // A project-relative path has no rooted prefix but is still plainly a file.
    word.contains('/')
        && (word.rsplit_once('.').is_some_and(|(stem, extension)| {
            !stem.is_empty()
                && !extension.is_empty()
                && extension.len() <= 8
                && extension.chars().all(|c| c.is_ascii_alphanumeric())
        })
        // A directory has no extension to recognise it by — `assets/raw/2024-
        // launch-footage` is the shape an operator `@`-mentions — so a plain
        // word somewhere in it stands in for one. Base64 has no such segment:
        // every run in an AWS secret key mixes case or carries digits, so a key
        // with slashes in it is still measured as a blob below.
        || word
            .split('/')
            .any(|segment| {
                segment.len() >= 3 && segment.chars().all(|c| c.is_ascii_lowercase())
            }))
}

fn looks_like_secret(word: &str) -> bool {
    let lower = word.to_lowercase();
    if SECRET_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    if looks_like_path(word) {
        return false;
    }
    // A long opaque blob with both letters and digits is a key often enough that
    // redacting it is the right default.
    let core: String = word
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    core.len() >= 24
        && core.chars().any(|c| c.is_ascii_digit())
        && core.chars().any(|c| c.is_ascii_alphabetic())
        && !core.contains(' ')
}

/// True when a field or header name announces that its value is a secret.
pub fn is_secret_key(key: &str) -> bool {
    let normalised: String = key
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    SECRET_KEYS.contains(&normalised.as_str())
}

fn strip_punctuation(word: &str) -> String {
    word.trim_matches(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .to_string()
}

/// How many words after a bare secret key are treated as its value.
///
/// A header carries a scheme before the value — `Authorization: Bearer <jwt>` —
/// so the word immediately after the key is not always the secret. Two words is
/// enough for every real form of that, and stopping there is what matters:
/// redacting to end of line meant "The token is refreshed in auth.rs before the
/// retry" was stored as "The token [redacted] [redacted] [redacted] [redacted]
/// [redacted] [redacted] [redacted]". A squad working on authentication code
/// wrote most of its conversation into that hole.
const WORDS_AFTER_SECRET_KEY: usize = 2;

/// A line that names a secret has its value removed. A `key=value` or
/// `key: value` pair is exact; a bare key covers the next couple of words,
/// because a scheme can sit between the key and the value.
fn redact_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut redacting = 0usize;
    let mut cursor = 0usize;
    while cursor < line.len() {
        let mut end = cursor;
        let whitespace = line[cursor..]
            .chars()
            .next()
            .is_some_and(char::is_whitespace);
        for (offset, character) in line[cursor..].char_indices() {
            if character.is_whitespace() != whitespace {
                break;
            }
            end = cursor + offset + character.len_utf8();
        }
        let word = &line[cursor..end];
        cursor = end;
        if whitespace {
            out.push_str(word);
            continue;
        }
        if redacting > 0 {
            redacting -= 1;
            out.push_str("[redacted]");
            continue;
        }

        if is_secret_key(&strip_punctuation(word)) {
            out.push_str(word);
            redacting = WORDS_AFTER_SECRET_KEY;
            continue;
        }

        if let Some((left, right)) = word.split_once(['=', ':']) {
            if is_secret_key(&strip_punctuation(left)) && !right.is_empty() {
                let separator = if word.contains('=') { '=' } else { ':' };
                // Only the value goes. A compact object is one whitespace-free
                // word — `{"token":"x","subject":"deploy"}` — so dropping the
                // whole remainder deleted every sibling field after the first
                // secret rather than redacting it.
                let tail = right
                    .find(',')
                    .map(|at| &right[at..])
                    .unwrap_or(if right.ends_with('}') { "}" } else { "" });
                out.push_str(&format!("{left}{separator}[redacted]{tail}"));
                // What followed the separator on this word may be a *scheme*
                // rather than the value — `Authorization:Bearer hunter2` writes
                // both without a space — so the next word is still suspect.
                // Redacting only this word leaked the token outright.
                //
                // The remainder is kept when it closes a JSON object, so a
                // compact `{"token":"x","subject":"deploy"}` does not lose every
                // sibling field after the first secret.
                redacting = if right.ends_with(',') || right.ends_with('}') {
                    0
                } else {
                    1
                };
                continue;
            }
        }

        if looks_like_secret(word) {
            out.push_str("[redacted]");
        } else {
            out.push_str(word);
        }
    }
    out
}

/// Replaces anything that resembles a credential. Applied to every message and
/// every piece of event metadata before it is stored or returned.
pub fn redact(text: &str) -> String {
    text.split('\n')
        .map(redact_line)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Recursively redacts a JSON value: string contents, and any value whose key
/// announces a secret. Keeps the structure so metadata stays useful.
pub fn redact_json(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::String(text) => serde_json::Value::String(redact(&text)),
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(redact_json).collect())
        }
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    if is_secret_key(&key) {
                        (key, serde_json::Value::String("[redacted]".to_string()))
                    } else {
                        (key, redact_json(value))
                    }
                })
                .collect(),
        ),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    struct WindowsCredentialCleanup(String);

    #[cfg(target_os = "windows")]
    impl Drop for WindowsCredentialCleanup {
        fn drop(&mut self) {
            let _ = MacOsKeychainCredentialStore.remove(&self.0);
        }
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_targets_are_scoped_and_reject_ambiguous_ids() {
        let target = MacOsKeychainCredentialStore::windows_target("auth.session").unwrap();
        assert_eq!(target.last().copied(), Some(0));
        assert_eq!(
            String::from_utf16(&target[..target.len() - 1]).unwrap(),
            "com.proofstack.credentials/proofstack/auth.session"
        );

        for invalid in ["", "provider/id", "provider\\id", "provider\nid"] {
            assert!(
                MacOsKeychainCredentialStore::windows_target(invalid).is_err(),
                "accepted invalid Windows credential id: {invalid:?}"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn keychain_access_group_matches_the_signed_bundle() {
        assert_eq!(KEYCHAIN_ACCESS_GROUP, "C5L6LJRBL7.com.proofstack.desktop");
        assert_eq!(ERR_SEC_ITEM_NOT_FOUND, -25300);
        assert_eq!(ERR_SEC_MISSING_ENTITLEMENT, -34018);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn encrypted_file_vault_round_trips_a_secret() {
        let root = std::env::temp_dir().join(format!(
            "proofstack-vault-roundtrip-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let mut values = HashMap::new();
        values.insert("openai".to_string(), "sk-file-vault-secret".to_string());
        let plaintext = serde_json::to_vec(&values).unwrap();
        seal_vault(&root, &plaintext).expect("vault should seal");
        let opened = open_vault_file(&root)
            .expect("vault should open")
            .expect("vault should contain bytes");
        assert_eq!(opened, plaintext);
        assert!(vault_path(&root).exists());
        assert!(vault_key_path(&root).exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn unavailable_message_names_the_active_secure_store() {
        #[cfg(target_os = "macos")]
        {
            assert!(KEYCHAIN_UNAVAILABLE.contains("credential vault"));
            assert!(!KEYCHAIN_UNAVAILABLE.contains("Windows Credential Manager"));
        }

        #[cfg(target_os = "windows")]
        {
            assert!(KEYCHAIN_UNAVAILABLE.contains("Windows Credential Manager"));
            assert!(!KEYCHAIN_UNAVAILABLE.contains("macOS Keychain"));
        }

        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        assert!(KEYCHAIN_UNAVAILABLE.contains("not available on this platform"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_credential_manager_round_trip_persists_a_secret() {
        let provider_id = format!("proofstack.test.{}", std::process::id());
        let _cleanup = WindowsCredentialCleanup(provider_id.clone());
        let store = MacOsKeychainCredentialStore;
        let _ = store.remove(&provider_id);

        let status = store
            .save(&provider_id, "proofstack-windows-test-secret")
            .expect("Windows Credential Manager should accept a generic credential");
        assert!(status.configured);
        assert_eq!(status.provider_availability, "credentialStoreAvailable");
        assert_eq!(status.last_four_characters.as_deref(), Some("cret"));
        assert_eq!(
            store
                .read(&provider_id)
                .expect("credential should be readable")
                .as_deref(),
            Some("proofstack-windows-test-secret")
        );

        let removed = store
            .remove(&provider_id)
            .expect("credential removal should succeed");
        assert!(!removed.configured);
        assert!(store
            .read(&provider_id)
            .expect("removed credential should be readable as absent")
            .is_none());
    }

    #[test]
    fn the_disabled_store_is_never_available() {
        let store = DisabledCredentialStore;

        assert!(!store.is_available());
        assert!(!store.status("openai").configured);
        assert_eq!(store.status("openai").validation_status, "unavailable");
    }

    #[test]
    fn the_disabled_store_refuses_to_save_and_never_stores_plain_text() {
        let store = DisabledCredentialStore;

        let error = store
            .save("openai", "sk-abcdef1234567890abcdef")
            .unwrap_err();

        assert!(matches!(error, CredentialError::StoreUnavailable(_)));
        assert!(!error.message().contains("sk-"));
        assert!(!store.status("openai").configured);
        assert!(store.status("openai").last_four_characters.is_none());
    }

    #[test]
    fn removing_from_the_disabled_store_is_a_safe_no_op() {
        assert!(DisabledCredentialStore.remove("anthropic").is_ok());
    }

    #[test]
    fn common_key_shapes_are_redacted() {
        for secret in [
            "sk-proj-abc123def456ghi789jkl",
            "sk_live_9f8e7d6c5b4a3928171615",
            "ghp_ABCdef1234567890ABCdef1234",
            "xoxb-1234-5678-abcdefghijklmno",
            "AKIAIOSFODNN7EXAMPLE",
        ] {
            let redacted = redact(&format!("provider failed with key {secret}"));
            assert!(
                !redacted.contains(secret),
                "secret survived redaction: {secret}"
            );
            assert!(redacted.contains("[redacted]"));
        }
    }

    #[test]
    fn authorization_headers_are_redacted() {
        assert!(!redact("Authorization: Bearer abc123def456ghi789").contains("abc123"));
        assert!(!redact("authorization=Bearer sk-abc123def456").contains("sk-abc"));
        assert!(!redact("x-api-key: 0123456789abcdef0123").contains("0123456789abcdef"));
    }

    #[test]
    fn naming_a_secret_does_not_erase_the_rest_of_the_sentence() {
        // Redacting to end of line turned an ordinary sentence into a row of
        // markers. A squad reviewing authentication code writes sentences like
        // these constantly, and most of its conversation went into that hole.
        let prose = redact("The token is refreshed in auth.rs before the retry.");
        assert!(prose.contains("auth.rs"), "{prose}");
        assert!(prose.contains("before the retry"), "{prose}");

        let review =
            redact("builder-1 moved the password check into verify_password and added a test.");
        assert!(review.contains("verify_password"), "{review}");
        assert!(review.contains("added a test"), "{review}");

        // The value beside the key still goes, and so does a scheme in front of it.
        assert!(!redact("Authorization: Bearer abc123def456ghi789").contains("abc123"));
        // Including when the scheme is written without a space, where the token
        // is short enough that no blob heuristic would have caught it.
        let tight = redact("Authorization:Bearer hunter2secretvalue");
        assert!(!tight.contains("hunter2"), "{tight}");
        assert!(!redact("Authorization:Basic dXNlcjpwYXNz").contains("dXNlcjpwYXNz"));
        // A compact JSON object keeps its siblings.
        let compact = redact("{\"token\":\"x\",\"subject\":\"deploy\"}");
        assert!(compact.contains("subject"), "{compact}");
        assert!(!compact.contains("\"x\""), "{compact}");
        let after = redact("api_key sk-live-9999888877776666 was rotated on Tuesday");
        assert!(!after.contains("sk-live"), "{after}");
        assert!(after.contains("Tuesday"), "{after}");
    }

    #[test]
    fn json_metadata_is_redacted_by_key_and_by_value() {
        let value = serde_json::json!({
            "providerId": "openai",
            "authorization": "Bearer sk-abcd1234efgh5678ijkl",
            "nested": { "apiKey": "sk-proj-zzzz1111yyyy2222" },
            "note": "sent with key sk-live-9999888877776666"
        });

        let redacted = serde_json::to_string(&redact_json(value)).unwrap();

        assert!(!redacted.contains("sk-abcd1234"));
        assert!(!redacted.contains("sk-proj-zzzz"));
        assert!(!redacted.contains("sk-live-9999"));
        assert!(redacted.contains("openai"));
        assert!(redacted.contains("[redacted]"));
    }

    #[test]
    fn ordinary_prose_survives_redaction() {
        let message = "Planning completed for project proofstack in 12 ms";

        assert_eq!(redact(message), message);
    }

    #[test]
    fn redaction_preserves_non_secret_whitespace_exactly() {
        let message = "  aligned\ttext    stays\n\nindented  line\n";
        assert_eq!(redact(message), message);
    }

    #[test]
    fn the_board_path_a_squad_agent_names_survives_redaction() {
        // Every board path carries a digit, because the handle supplies one.
        // Stripping the separators turned this into a 40-character run of
        // alphanumerics and the reader was handed `[redacted]` instead of the
        // file it had just been told to open.
        for path in [
            "/Users/me/.proofstack/swarm/marketing-video/boards/scout-1/findings.md",
            ".proofstack/swarm/marketing-video/boards/reviewer-1/review-notes.md",
            "./demo-site/index.html",
            "../proofstack-workspace/boards/builder-2/report.md",
            "~/projects/proofstack/.proofstack/swarm/demo/boards/builder-1/log.txt",
        ] {
            assert_eq!(redact(path), path, "a board path was redacted away");
            assert_eq!(
                redact(&format!("Posted the report to {path} — take a look.")),
                format!("Posted the report to {path} — take a look.")
            );
        }
    }

    #[test]
    fn a_directory_an_operator_mentioned_survives_redaction() {
        // A folder has no extension to recognise it by, so the exemption that
        // saved board files left every `@`-mentioned directory behind: an
        // operator who wrote `@assets/raw/2024-launch-footage` had the squad
        // told to look in `[redacted]`.
        for directory in [
            "assets/raw/2024-launch-footage",
            "packages/design-system/src/tokens",
            "src/components/proofswarm",
            ".proofstack/swarm/marketing-video/boards/scout-1",
        ] {
            assert_eq!(redact(directory), directory, "a directory was redacted");
            assert_eq!(
                redact(&format!("Source footage is in {directory}")),
                format!("Source footage is in {directory}")
            );
        }
    }

    #[test]
    fn a_slash_separated_key_is_still_redacted() {
        // The exemption is for paths, not for anything containing a slash: an
        // AWS secret access key is base64 and carries them too.
        for secret in [
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEYzz",
            "AKIAIOSFODNN7EXAMPLE",
            "ghp_16CharactersOfTokenAndThenSome123",
        ] {
            assert!(
                !redact(secret).contains(secret),
                "{secret} escaped redaction"
            );
        }
    }
}
