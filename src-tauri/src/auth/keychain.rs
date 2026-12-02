use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::auth::types::{
    institution_keyring_key, platform_keyring_key, CredentialStore, StoredCredential,
    KEYRING_SERVICE,
};
use crate::error::{LockerError, LockerResult};

/// Filename of the AEAD-encrypted credential store inside the OS app-data directory
/// (strictly outside the user's vault folder and SQLite database).
pub const ENCRYPTED_CREDENTIALS_FILENAME: &str = "credentials.enc";

/// Filename of the isolated AEAD-encrypted credential store used in local debug builds
/// so dev runs never collide with a release installation's `credentials.enc` or OS Keychain ACLs.
#[cfg(any(debug_assertions, test))]
pub const DEV_ENCRYPTED_CREDENTIALS_FILENAME: &str = "credentials.dev.enc";

/// Filename of the owner-only (`0600`) master key file used by `DevFileMasterKeyBackend`
/// in local debug builds to avoid repeated macOS Keychain ACL prompts on ad-hoc rebuilds.
#[cfg(any(debug_assertions, test))]
pub const DEV_MASTER_KEY_FILENAME: &str = "dev-master.key";

/// Account identifier inside the OS credential manager holding the 32-byte master key.
pub const MASTER_KEY_ENTRY: &str = "master_key_v1";

/// Envelope header: 4-byte magic (`LCKR`) + 1-byte format version (`1`).
/// Also authenticated as AEAD associated data (AAD).
const ENVELOPE_HEADER: &[u8; 5] = b"LCKR\x01";
const NONCE_LEN: usize = 24;
const MASTER_KEY_LEN: usize = 32;
const PAYLOAD_VERSION: u8 = 1;

/// Minimal secret-backend abstraction for the OS credential manager (`keyring`).
///
/// Storing only a single 32-byte master key in the OS credential store avoids
/// Windows Credential Manager's 2,560-byte blob limit on large SSO cookie jars
/// and reduces keychain access prompts on macOS.
pub trait MasterKeyBackend: Send + Sync {
    fn get_secret(&self, key: &str) -> LockerResult<Option<Zeroizing<String>>>;
    fn set_secret(&self, key: &str, secret: &str) -> LockerResult<()>;
    fn delete_secret(&self, key: &str) -> LockerResult<()>;
}

/// Production OS credential backend backed by `keyring`
/// (macOS Keychain, Windows Credential Manager, or Linux FreeDesktop Secret Service).
#[derive(Debug, Clone)]
pub struct OsKeyringBackend {
    service: String,
}

impl Default for OsKeyringBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl OsKeyringBackend {
    pub fn new() -> Self {
        Self {
            service: KEYRING_SERVICE.to_string(),
        }
    }

    pub fn with_service(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> LockerResult<keyring::Entry> {
        keyring::Entry::new(&self.service, key)
            .map_err(|err| format_keyring_error("initialize", &err))
    }
}

impl MasterKeyBackend for OsKeyringBackend {
    fn get_secret(&self, key: &str) -> LockerResult<Option<Zeroizing<String>>> {
        let entry = self.entry(key)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(format_keyring_error("read from", &err)),
        }
    }

    fn set_secret(&self, key: &str, secret: &str) -> LockerResult<()> {
        let entry = self.entry(key)?;
        entry
            .set_password(secret)
            .map_err(|err| format_keyring_error("save to", &err))
    }

    fn delete_secret(&self, key: &str) -> LockerResult<()> {
        let entry = self.entry(key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(format_keyring_error("delete from", &err)),
        }
    }
}

/// Local-development-only `MasterKeyBackend` that stores the envelope master key in an
/// owner-only (`0600` on Unix) file inside the OS app-data directory.
///
/// Only compiled in debug/test builds (`cfg(any(debug_assertions, test))`) so ad-hoc signed
/// local `tauri dev` binaries do not trigger macOS login Keychain ACL prompts on every rebuild,
/// while release builds unconditionally use `OsKeyringBackend`.
#[cfg(any(debug_assertions, test))]
#[derive(Debug, Clone)]
pub struct DevFileMasterKeyBackend {
    key_path: PathBuf,
}

#[cfg(any(debug_assertions, test))]
impl DevFileMasterKeyBackend {
    pub fn new(key_path: PathBuf) -> Self {
        Self { key_path }
    }

    pub fn key_path(&self) -> &Path {
        &self.key_path
    }
}

#[cfg(any(debug_assertions, test))]
impl MasterKeyBackend for DevFileMasterKeyBackend {
    fn get_secret(&self, key: &str) -> LockerResult<Option<Zeroizing<String>>> {
        if key != MASTER_KEY_ENTRY {
            // Dev file backend only holds the envelope master key; there are no legacy
            // per-institution OS keyring entries to migrate.
            return Ok(None);
        }

        match fs::read_to_string(&self.key_path) {
            Ok(raw) => {
                let raw = Zeroizing::new(raw);
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(Zeroizing::new(trimmed.to_string())))
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(
                LockerError::internal("Failed to read local dev master key file")
                    .with_details(err.to_string()),
            ),
        }
    }

    fn set_secret(&self, key: &str, secret: &str) -> LockerResult<()> {
        if key != MASTER_KEY_ENTRY {
            return Err(LockerError::internal(
                "Dev file master key backend only supports storing the master key entry",
            ));
        }

        atomic_write_secret_file(&self.key_path, secret.as_bytes())
    }

    fn delete_secret(&self, key: &str) -> LockerResult<()> {
        if key != MASTER_KEY_ENTRY {
            // Ignore best-effort legacy per-institution keyring cleanup calls so they never
            // remove the dev master key file.
            return Ok(());
        }

        match fs::remove_file(&self.key_path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(
                LockerError::internal("Failed to delete local dev master key file")
                    .with_details(err.to_string()),
            ),
        }
    }
}

fn format_keyring_error(action: &str, err: &keyring::Error) -> LockerError {
    let hint = match err {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            #[cfg(target_os = "linux")]
            {
                " Ensure a FreeDesktop Secret Service daemon (such as gnome-keyring or KWallet) is installed, running, and unlocked."
            }
            #[cfg(target_os = "macos")]
            {
                " Check that your macOS login Keychain is unlocked and Locker is permitted to access it."
            }
            #[cfg(target_os = "windows")]
            {
                " Check that Windows Credential Manager is accessible for your user account."
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
            {
                ""
            }
        }
        _ => "",
    };

    LockerError::internal(format!("Failed to {action} OS credential store.{hint}"))
        .with_details(err.to_string())
}

#[derive(Serialize, Deserialize)]
struct CredentialVaultPayload {
    version: u8,
    entries: BTreeMap<String, StoredCredential>,
}

impl Default for CredentialVaultPayload {
    fn default() -> Self {
        Self {
            version: PAYLOAD_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

struct EnvelopeStoreState {
    cached_master_key: Option<Zeroizing<[u8; MASTER_KEY_LEN]>>,
}

/// Cross-platform production credential store using envelope encryption:
/// - A single 32-byte random master key is stored in the native OS credential store
///   (macOS Keychain, Windows Credential Manager, or Linux Secret Service).
/// - Serialized Canvas credentials (PATs and arbitrary-sized SSO cookie jars) are encrypted
///   with XChaCha20-Poly1305 using a fresh 192-bit random nonce per write and stored atomically
///   in the OS app-data directory (`credentials.enc`, `0600` on Unix) — never in SQLite, logs,
///   or the user's vault directory.
/// - Transparently migrates any legacy per-institution `keyring` entries on read.
pub struct EncryptedCredentialStore {
    file_path: PathBuf,
    backend: Arc<dyn MasterKeyBackend>,
    state: Mutex<EnvelopeStoreState>,
}

impl fmt::Debug for EncryptedCredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedCredentialStore")
            .field("file_path", &self.file_path)
            .finish()
    }
}

impl EncryptedCredentialStore {
    /// Creates an envelope-encrypted credential store using the native OS credential manager
    /// and storing ciphertext at `file_path`.
    pub fn new(file_path: PathBuf) -> Self {
        Self::with_backend(file_path, Arc::new(OsKeyringBackend::new()))
    }

    /// Creates an envelope-encrypted credential store backed by an owner-only (`0600`) local
    /// master key file for debug/development runs.
    #[cfg(any(debug_assertions, test))]
    pub fn new_dev_file(file_path: PathBuf, key_path: PathBuf) -> Self {
        Self::with_backend(file_path, Arc::new(DevFileMasterKeyBackend::new(key_path)))
    }

    /// Creates an envelope-encrypted credential store with an explicit `MasterKeyBackend`
    /// (used for deterministic unit tests without touching the host OS keychain).
    pub fn with_backend(file_path: PathBuf, backend: Arc<dyn MasterKeyBackend>) -> Self {
        Self {
            file_path,
            backend,
            state: Mutex::new(EnvelopeStoreState {
                cached_master_key: None,
            }),
        }
    }

    pub fn file_path(&self) -> &Path {
        &self.file_path
    }

    /// Loads an existing master key from cache or the OS backend without creating one.
    ///
    /// Propagates OS backend access errors so a locked/unavailable credential store is never
    /// mistaken for a missing key.
    fn load_existing_master_key(
        &self,
        state: &mut EnvelopeStoreState,
    ) -> LockerResult<Option<Zeroizing<[u8; MASTER_KEY_LEN]>>> {
        if let Some(ref cached) = state.cached_master_key {
            return Ok(Some(cached.clone()));
        }

        let Some(hex_secret) = self.backend.get_secret(MASTER_KEY_ENTRY)? else {
            return Ok(None);
        };

        let Some(decoded) = decode_master_key_hex(&hex_secret) else {
            tracing::warn!(
                "Stored OS credential master key is malformed; existing encrypted credentials cannot be decrypted"
            );
            return Ok(None);
        };

        state.cached_master_key = Some(decoded.clone());
        Ok(Some(decoded))
    }

    /// Loads the existing master key, or generates and persists a new 32-byte key in the OS
    /// credential store if none exists yet (or if the stored key was malformed).
    fn get_or_create_master_key(
        &self,
        state: &mut EnvelopeStoreState,
    ) -> LockerResult<Zeroizing<[u8; MASTER_KEY_LEN]>> {
        if let Some(existing) = self.load_existing_master_key(state)? {
            return Ok(existing);
        }

        let generated = XChaCha20Poly1305::generate_key(&mut OsRng);
        let mut raw = Zeroizing::new([0u8; MASTER_KEY_LEN]);
        raw.copy_from_slice(generated.as_slice());

        let encoded = Zeroizing::new(hex::encode(raw.as_slice()));
        self.backend.set_secret(MASTER_KEY_ENTRY, &encoded)?;

        state.cached_master_key = Some(raw.clone());
        Ok(raw)
    }

    /// Reads and decrypts the credential vault payload from disk if present.
    ///
    /// Returns `Ok(None)` if the file does not exist, if the master key is absent, or if the
    /// ciphertext is corrupted/undecryptable (logging a warning without exposing secrets so the
    /// user can reconnect cleanly instead of bricking startup).
    fn read_vault_payload(
        &self,
        state: &mut EnvelopeStoreState,
    ) -> LockerResult<Option<CredentialVaultPayload>> {
        let ciphertext = match fs::read(&self.file_path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(LockerError::internal(
                    "Failed to read encrypted credential store from disk",
                )
                .with_details(err.to_string()));
            }
        };

        let Some(master_key) = self.load_existing_master_key(state)? else {
            tracing::warn!(
                path = %self.file_path.display(),
                "Encrypted credential file exists but master key is missing from OS credential store; credentials require reconnect"
            );
            return Ok(None);
        };

        if let Some(payload) = decrypt_payload(&master_key, &ciphertext) {
            return Ok(Some(payload));
        }

        // If the cached key failed to decrypt, retry once with a fresh read from the OS backend
        // in case another process rotated the key.
        state.cached_master_key = None;
        if let Some(fresh_key) = self.load_existing_master_key(state)? {
            if let Some(payload) = decrypt_payload(&fresh_key, &ciphertext) {
                return Ok(Some(payload));
            }
        }

        tracing::warn!(
            path = %self.file_path.display(),
            "Encrypted credential file could not be decrypted or is corrupted; credentials require reconnect"
        );
        Ok(None)
    }

    fn write_vault_payload(
        &self,
        master_key: &Zeroizing<[u8; MASTER_KEY_LEN]>,
        payload: &CredentialVaultPayload,
    ) -> LockerResult<()> {
        let envelope = encrypt_payload(master_key, payload)?;
        atomic_write_secret_file(&self.file_path, &envelope)
    }

    /// Attempts to read a legacy pre-envelope per-institution entry directly from `keyring`.
    fn read_legacy_keyring_entry(
        &self,
        keyring_key: &str,
    ) -> LockerResult<Option<StoredCredential>> {
        let Some(raw_json) = self.backend.get_secret(keyring_key)? else {
            return Ok(None);
        };

        match serde_json::from_str::<StoredCredential>(&raw_json) {
            Ok(cred) => Ok(Some(cred)),
            Err(_) => {
                tracing::warn!(
                    key = %keyring_key,
                    "Legacy OS credential entry is malformed; ignoring"
                );
                Ok(None)
            }
        }
    }
    fn save_key(
        &self,
        key: &str,
        credential: &StoredCredential,
        cleanup_legacy_keyring: bool,
    ) -> LockerResult<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;

        let master_key = self.get_or_create_master_key(&mut state)?;
        let mut payload = self.read_vault_payload(&mut state)?.unwrap_or_default();

        payload.entries.insert(key.to_string(), credential.clone());
        self.write_vault_payload(&master_key, &payload)?;

        if cleanup_legacy_keyring {
            // Best-effort cleanup of any legacy per-institution entry in the OS keyring.
            if let Err(err) = self.backend.delete_secret(key) {
                tracing::warn!(
                    key = %key,
                    error = %err,
                    "Failed to clean up legacy OS credential entry after save"
                );
            }
        }

        Ok(())
    }

    fn load_key(
        &self,
        key: &str,
        migrate_legacy_keyring: bool,
    ) -> LockerResult<Option<StoredCredential>> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;

        let mut existing_payload = self.read_vault_payload(&mut state)?;

        if let Some(cred) = existing_payload
            .as_ref()
            .and_then(|p| p.entries.get(key).cloned())
        {
            return Ok(Some(cred));
        }

        if !migrate_legacy_keyring {
            return Ok(None);
        }

        // Fallback: check for a legacy pre-envelope entry in the OS keyring and transparently
        // migrate it into the encrypted store.
        let Some(legacy_cred) = self.read_legacy_keyring_entry(key)? else {
            return Ok(None);
        };

        let master_key = self.get_or_create_master_key(&mut state)?;
        let payload = existing_payload.get_or_insert_with(CredentialVaultPayload::default);
        payload.entries.insert(key.to_string(), legacy_cred.clone());
        self.write_vault_payload(&master_key, payload)?;

        if let Err(err) = self.backend.delete_secret(key) {
            tracing::warn!(
                key = %key,
                error = %err,
                "Migrated legacy credential to encrypted store, but failed to delete old OS keyring entry"
            );
        }

        Ok(Some(legacy_cred))
    }

    fn delete_key(&self, key: &str, delete_legacy_keyring: bool) -> LockerResult<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;

        if let Some(mut payload) = self.read_vault_payload(&mut state)? {
            if payload.entries.remove(key).is_some() {
                if payload.entries.is_empty() {
                    match fs::remove_file(&self.file_path) {
                        Ok(()) => {}
                        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                        Err(err) => {
                            return Err(LockerError::internal(
                                "Failed to remove empty encrypted credential file",
                            )
                            .with_details(err.to_string()));
                        }
                    }
                } else {
                    let master_key = self.get_or_create_master_key(&mut state)?;
                    self.write_vault_payload(&master_key, &payload)?;
                }
            }
        }

        if delete_legacy_keyring {
            // Also delete any legacy per-institution entry if present.
            self.backend.delete_secret(key)?;
        }
        Ok(())
    }
}

impl CredentialStore for EncryptedCredentialStore {
    fn save(&self, institution_id: &str, credential: &StoredCredential) -> LockerResult<()> {
        let key = institution_keyring_key(institution_id);
        self.save_key(&key, credential, true)
    }

    fn load(&self, institution_id: &str) -> LockerResult<Option<StoredCredential>> {
        let key = institution_keyring_key(institution_id);
        self.load_key(&key, true)
    }

    fn delete(&self, institution_id: &str) -> LockerResult<()> {
        let key = institution_keyring_key(institution_id);
        self.delete_key(&key, true)
    }

    fn save_platform(
        &self,
        platform: &str,
        account_id: &str,
        credential: &StoredCredential,
    ) -> LockerResult<()> {
        let key = platform_keyring_key(platform, account_id);
        self.save_key(&key, credential, false)
    }

    fn load_platform(
        &self,
        platform: &str,
        account_id: &str,
    ) -> LockerResult<Option<StoredCredential>> {
        let key = platform_keyring_key(platform, account_id);
        self.load_key(&key, false)
    }

    fn delete_platform(&self, platform: &str, account_id: &str) -> LockerResult<()> {
        let key = platform_keyring_key(platform, account_id);
        self.delete_key(&key, false)
    }
}

fn decode_master_key_hex(encoded: &str) -> Option<Zeroizing<[u8; MASTER_KEY_LEN]>> {
    let bytes = Zeroizing::new(hex::decode(encoded.trim()).ok()?);
    if bytes.len() != MASTER_KEY_LEN {
        return None;
    }
    let mut key = Zeroizing::new([0u8; MASTER_KEY_LEN]);
    key.copy_from_slice(&bytes);
    Some(key)
}

fn encrypt_payload(
    master_key: &Zeroizing<[u8; MASTER_KEY_LEN]>,
    payload: &CredentialVaultPayload,
) -> LockerResult<Vec<u8>> {
    let plaintext = Zeroizing::new(
        serde_json::to_vec(payload)
            .map_err(|_| LockerError::internal("Failed to serialize credential store payload"))?,
    );

    let cipher = XChaCha20Poly1305::new(Key::from_slice(&**master_key));
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);

    let ciphertext = cipher
        .encrypt(
            &nonce,
            Payload {
                msg: plaintext.as_slice(),
                aad: ENVELOPE_HEADER,
            },
        )
        .map_err(|_| LockerError::internal("Failed to encrypt credential store payload"))?;

    let mut out = Vec::with_capacity(ENVELOPE_HEADER.len() + NONCE_LEN + ciphertext.len());
    out.extend_from_slice(ENVELOPE_HEADER);
    out.extend_from_slice(nonce.as_slice());
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

fn decrypt_payload(
    master_key: &Zeroizing<[u8; MASTER_KEY_LEN]>,
    envelope: &[u8],
) -> Option<CredentialVaultPayload> {
    let min_len = ENVELOPE_HEADER.len() + NONCE_LEN + 16; // header + nonce + Poly1305 tag
    if envelope.len() < min_len {
        return None;
    }
    if &envelope[..ENVELOPE_HEADER.len()] != ENVELOPE_HEADER {
        return None;
    }

    let nonce_start = ENVELOPE_HEADER.len();
    let ciphertext_start = nonce_start + NONCE_LEN;
    let nonce = XNonce::from_slice(&envelope[nonce_start..ciphertext_start]);
    let ciphertext = &envelope[ciphertext_start..];

    let cipher = XChaCha20Poly1305::new(Key::from_slice(&**master_key));
    let plaintext = Zeroizing::new(
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad: ENVELOPE_HEADER,
                },
            )
            .ok()?,
    );

    let payload: CredentialVaultPayload = serde_json::from_slice(&plaintext).ok()?;
    if payload.version != PAYLOAD_VERSION {
        return None;
    }
    Some(payload)
}

/// Atomically writes `bytes` to `path` with owner-only (`0600`) permissions on Unix from creation.
fn atomic_write_secret_file(path: &Path, bytes: &[u8]) -> LockerResult<()> {
    let parent = path.parent().ok_or_else(|| {
        LockerError::internal("Encrypted credential file path has no parent directory")
    })?;
    fs::create_dir_all(parent).map_err(|err| {
        LockerError::internal("Failed to create app data directory for credential store")
            .with_details(err.to_string())
    })?;

    let tmp_path = parent.join(format!(".credentials-tmp-{}", Uuid::new_v4()));

    let write_res = (|| -> std::io::Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(
            LockerError::internal("Failed to write encrypted credential store")
                .with_details(err.to_string()),
        );
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(
            LockerError::internal("Failed to finalize encrypted credential store")
                .with_details(err.to_string()),
        );
    }

    Ok(())
}

/// Deterministic, thread-safe in-memory credential store for unit and integration tests
/// that must never touch the host OS Keychain.
#[derive(Default)]
pub struct MemoryCredentialStore {
    entries: RwLock<HashMap<String, StoredCredential>>,
}

impl fmt::Debug for MemoryCredentialStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.read().map(|map| map.len()).unwrap_or(0);
        f.debug_struct("MemoryCredentialStore")
            .field("stored_institutions", &count)
            .finish()
    }
}

impl MemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.entries.read().map(|map| map.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) -> LockerResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        guard.clear();
        Ok(())
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn save(&self, institution_id: &str, credential: &StoredCredential) -> LockerResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        guard.insert(institution_keyring_key(institution_id), credential.clone());
        Ok(())
    }

    fn load(&self, institution_id: &str) -> LockerResult<Option<StoredCredential>> {
        let guard = self
            .entries
            .read()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        Ok(guard.get(&institution_keyring_key(institution_id)).cloned())
    }

    fn delete(&self, institution_id: &str) -> LockerResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        guard.remove(&institution_keyring_key(institution_id));
        Ok(())
    }

    fn save_platform(
        &self,
        platform: &str,
        account_id: &str,
        credential: &StoredCredential,
    ) -> LockerResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        guard.insert(
            platform_keyring_key(platform, account_id),
            credential.clone(),
        );
        Ok(())
    }

    fn load_platform(
        &self,
        platform: &str,
        account_id: &str,
    ) -> LockerResult<Option<StoredCredential>> {
        let guard = self
            .entries
            .read()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        Ok(guard
            .get(&platform_keyring_key(platform, account_id))
            .cloned())
    }

    fn delete_platform(&self, platform: &str, account_id: &str) -> LockerResult<()> {
        let mut guard = self
            .entries
            .write()
            .map_err(|_| LockerError::internal("Credential store lock poisoned"))?;
        guard.remove(&platform_keyring_key(platform, account_id));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::types::StoredCookie;
    use tempfile::TempDir;

    #[derive(Default)]
    struct MockMasterKeyBackend {
        secrets: Mutex<HashMap<String, String>>,
        fail_all: Mutex<Option<String>>,
    }

    impl MockMasterKeyBackend {
        fn new() -> Self {
            Self::default()
        }

        fn set_failure(&self, msg: Option<&str>) {
            *self.fail_all.lock().unwrap() = msg.map(ToOwned::to_owned);
        }

        fn insert_raw(&self, key: &str, value: &str) {
            self.secrets
                .lock()
                .unwrap()
                .insert(key.to_string(), value.to_string());
        }

        fn remove_raw(&self, key: &str) {
            self.secrets.lock().unwrap().remove(key);
        }

        fn keys(&self) -> Vec<String> {
            let mut k: Vec<String> = self.secrets.lock().unwrap().keys().cloned().collect();
            k.sort();
            k
        }

        fn get_raw(&self, key: &str) -> Option<String> {
            self.secrets.lock().unwrap().get(key).cloned()
        }
    }

    impl MasterKeyBackend for MockMasterKeyBackend {
        fn get_secret(&self, key: &str) -> LockerResult<Option<Zeroizing<String>>> {
            if let Some(ref msg) = *self.fail_all.lock().unwrap() {
                return Err(LockerError::internal(msg.clone()));
            }
            Ok(self
                .secrets
                .lock()
                .unwrap()
                .get(key)
                .cloned()
                .map(Zeroizing::new))
        }

        fn set_secret(&self, key: &str, secret: &str) -> LockerResult<()> {
            if let Some(ref msg) = *self.fail_all.lock().unwrap() {
                return Err(LockerError::internal(msg.clone()));
            }
            self.secrets
                .lock()
                .unwrap()
                .insert(key.to_string(), secret.to_string());
            Ok(())
        }

        fn delete_secret(&self, key: &str) -> LockerResult<()> {
            if let Some(ref msg) = *self.fail_all.lock().unwrap() {
                return Err(LockerError::internal(msg.clone()));
            }
            self.secrets.lock().unwrap().remove(key);
            Ok(())
        }
    }

    #[test]
    fn memory_credential_store_roundtrip_and_redaction() {
        let store = MemoryCredentialStore::new();
        assert!(store.is_empty());

        let pat = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "super-secret-token-123".into(),
        };
        store.save("inst_1", &pat).unwrap();
        assert_eq!(store.len(), 1);
        assert_eq!(store.load("inst_1").unwrap(), Some(pat.clone()));

        let debug_str = format!("{store:?} {pat:?}");
        assert!(!debug_str.contains("super-secret-token-123"));

        let cookies = StoredCredential::SessionCookies {
            base_url: "https://canvas.school.edu".into(),
            cookies: vec![StoredCookie {
                name: "canvas_session".into(),
                value: "secret-cookie-value".into(),
                domain: Some("canvas.school.edu".into()),
                path: Some("/".into()),
                secure: true,
                http_only: true,
                expires_at: None,
            }],
        };
        store.save("inst_1", &cookies).unwrap();
        assert_eq!(store.load("inst_1").unwrap(), Some(cookies.clone()));
        assert!(!format!("{cookies:?}").contains("secret-cookie-value"));

        store.delete("inst_1").unwrap();
        assert!(store.load("inst_1").unwrap().is_none());
        // Deleting a missing key is idempotent.
        store.delete("inst_1").unwrap();
        assert!(store.is_empty());
    }

    #[test]
    fn encrypted_store_roundtrip_large_cookie_jar_and_persistence() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());

        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());

        // Create a large SSO cookie jar (>10 KiB JSON, far larger than Windows Credential
        // Manager's 2,560-byte blob limit).
        let large_cookies: Vec<StoredCookie> = (0..25)
            .map(|i| StoredCookie {
                name: format!("session_cookie_{i}"),
                value: format!("val_{i}_{}", "x".repeat(420)),
                domain: Some(".school.instructure.com".into()),
                path: Some("/".into()),
                secure: true,
                http_only: true,
                expires_at: Some("2027-01-01T00:00:00Z".into()),
            })
            .collect();

        let sso_cred = StoredCredential::SessionCookies {
            base_url: "https://school.instructure.com".into(),
            cookies: large_cookies,
        };
        let pat_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://other.instructure.com".into(),
            token: "pat-super-secret-value-999".into(),
        };

        store.save("acct_sso", &sso_cred).unwrap();
        store.save("acct_pat", &pat_cred).unwrap();

        // Only a single compact 64-char hex master key is stored in the OS credential manager.
        assert_eq!(backend.keys(), vec![MASTER_KEY_ENTRY.to_string()]);
        let master_hex = backend.get_raw(MASTER_KEY_ENTRY).unwrap();
        assert_eq!(master_hex.len(), MASTER_KEY_LEN * 2);

        // On-disk file must be encrypted and must not leak plaintext secrets.
        let disk_bytes = fs::read(&file_path).unwrap();
        assert!(disk_bytes.starts_with(ENVELOPE_HEADER));
        let disk_lossy = String::from_utf8_lossy(&disk_bytes);
        assert!(!disk_lossy.contains("pat-super-secret-value-999"));
        assert!(!disk_lossy.contains("session_cookie_0"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&file_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Fresh store instance (simulating app restart) decrypts both credentials cleanly.
        let restarted = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        assert_eq!(restarted.load("acct_sso").unwrap(), Some(sso_cred));
        assert_eq!(restarted.load("acct_pat").unwrap(), Some(pat_cred));
        assert_eq!(restarted.load("nonexistent").unwrap(), None);

        // Deleting one leaves the other intact; deleting the last removes the file on disk.
        restarted.delete("acct_sso").unwrap();
        assert!(restarted.load("acct_sso").unwrap().is_none());
        assert!(restarted.load("acct_pat").unwrap().is_some());
        assert!(file_path.exists());

        restarted.delete("acct_pat").unwrap();
        assert!(restarted.load("acct_pat").unwrap().is_none());
        assert!(!file_path.exists());
    }

    #[test]
    fn encrypted_store_uses_fresh_nonce_each_write() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());
        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend);

        let pat = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "same-token".into(),
        };

        store.save("acct_1", &pat).unwrap();
        let first_bytes = fs::read(&file_path).unwrap();

        store.save("acct_1", &pat).unwrap();
        let second_bytes = fs::read(&file_path).unwrap();

        assert_ne!(first_bytes, second_bytes);
    }

    #[test]
    fn encrypted_store_migrates_legacy_keyring_entry() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());

        let legacy_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://legacy.instructure.com".into(),
            token: "legacy-pat-token".into(),
        };
        let legacy_key = institution_keyring_key("acct_legacy");
        backend.insert_raw(&legacy_key, &serde_json::to_string(&legacy_cred).unwrap());

        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        assert_eq!(
            store.load("acct_legacy").unwrap(),
            Some(legacy_cred.clone())
        );

        // Legacy entry should be removed and replaced by master key + encrypted file.
        assert_eq!(backend.keys(), vec![MASTER_KEY_ENTRY.to_string()]);
        assert!(file_path.exists());

        let restarted = EncryptedCredentialStore::with_backend(file_path, backend);
        assert_eq!(restarted.load("acct_legacy").unwrap(), Some(legacy_cred));
    }

    #[test]
    fn encrypted_store_recovers_gracefully_from_corrupt_file_or_missing_master_key() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());
        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());

        let pat = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "initial-token".into(),
        };
        store.save("acct_1", &pat).unwrap();

        // Case 1: Tamper with ciphertext on disk -> load returns Ok(None), save heals cleanly.
        let mut tampered = fs::read(&file_path).unwrap();
        let last = tampered.len() - 1;
        tampered[last] ^= 0xFF;
        fs::write(&file_path, &tampered).unwrap();

        let after_tamper =
            EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        assert_eq!(after_tamper.load("acct_1").unwrap(), None);

        let healed_pat = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "healed-token".into(),
        };
        after_tamper.save("acct_1", &healed_pat).unwrap();
        assert_eq!(after_tamper.load("acct_1").unwrap(), Some(healed_pat));

        // Case 2: User deletes master key from OS keychain -> load returns Ok(None), save heals.
        backend.remove_raw(MASTER_KEY_ENTRY);
        let after_key_wipe =
            EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        assert_eq!(after_key_wipe.load("acct_1").unwrap(), None);

        let reconnected = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "reconnected-token".into(),
        };
        after_key_wipe.save("acct_1", &reconnected).unwrap();
        assert_eq!(after_key_wipe.load("acct_1").unwrap(), Some(reconnected));
    }

    #[test]
    fn encrypted_store_propagates_backend_outage_without_overwriting_file() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());

        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        let original = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "original-token".into(),
        };
        store.save("acct_1", &original).unwrap();
        let snapshot_before = fs::read(&file_path).unwrap();

        // Simulate a locked/unavailable OS credential store (e.g. Linux without Secret Service).
        backend.set_failure(Some("Secret Service unavailable"));
        let locked_store =
            EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        assert!(locked_store.load("acct_1").is_err());
        assert!(locked_store.save("acct_2", &original).is_err());

        // On-disk ciphertext must remain completely untouched during backend outage.
        assert_eq!(fs::read(&file_path).unwrap(), snapshot_before);

        // Once the OS credential store is available again, original credentials load intact.
        backend.set_failure(None);
        assert_eq!(locked_store.load("acct_1").unwrap(), Some(original));
    }

    #[test]
    fn canvas_and_external_platform_credentials_coexist_in_v1_envelope_without_double_prefix() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());
        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());

        let canvas_cred = StoredCredential::SessionCookies {
            base_url: "https://northstate.instructure.com".into(),
            cookies: vec![StoredCookie {
                name: "canvas_session".into(),
                value: "canvas-secret-cookie".into(),
                domain: Some("northstate.instructure.com".into()),
                path: Some("/".into()),
                secure: true,
                http_only: true,
                expires_at: None,
            }],
        };
        let gs_cred = StoredCredential::SessionCookies {
            base_url: "https://www.gradescope.com".into(),
            cookies: vec![
                StoredCookie {
                    name: "_gradescope_session".into(),
                    value: "gs-session-secret".into(),
                    domain: Some("www.gradescope.com".into()),
                    path: Some("/".into()),
                    secure: true,
                    http_only: true,
                    expires_at: None,
                },
                StoredCookie {
                    name: "signed_token".into(),
                    value: "gs-signed-token".into(),
                    domain: Some(".gradescope.com".into()),
                    path: Some("/".into()),
                    secure: true,
                    http_only: true,
                    expires_at: None,
                },
            ],
        };
        let gh_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://github.northstate.edu".into(),
            token: "ghp_gt_enterprise_token".into(),
        };
        let ed_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://us.edstem.org".into(),
            token: "ed_api_token_secret".into(),
        };

        // Even with the same logical account_id string, Canvas and external platform keys
        // occupy distinct namespaces inside credentials.enc.
        store.save("shared_id", &canvas_cred).unwrap();
        store
            .save_platform("gradescope", "shared_id", &gs_cred)
            .unwrap();
        store.save_platform("github", "gh_1", &gh_cred).unwrap();
        store
            .save_platform("ed_discussion", "ed_1", &ed_cred)
            .unwrap();

        // Inspect decrypted v1 envelope payload directly to assert exact key format
        // and PAYLOAD_VERSION = 1 backward compatibility.
        let disk_bytes = fs::read(&file_path).unwrap();
        assert!(disk_bytes.starts_with(ENVELOPE_HEADER));
        let master_hex = backend.get_raw(MASTER_KEY_ENTRY).unwrap();
        let master_key = decode_master_key_hex(&master_hex).unwrap();
        let payload = decrypt_payload(&master_key, &disk_bytes).expect("decrypt v1 payload");
        assert_eq!(payload.version, PAYLOAD_VERSION);
        let keys: Vec<&String> = payload.entries.keys().collect();
        assert_eq!(
            keys,
            vec![
                "institution:shared_id",
                "platform:ed_discussion:ed_1",
                "platform:github:gh_1",
                "platform:gradescope:shared_id",
            ]
        );
        // Strictly ensure no double-prefixed `institution:platform:...` keys exist.
        assert!(!payload
            .entries
            .keys()
            .any(|k| k.starts_with("institution:platform:")));

        // Fresh store instance (simulating restart) reads every credential cleanly.
        let restarted = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());
        assert_eq!(
            restarted.load("shared_id").unwrap(),
            Some(canvas_cred.clone())
        );
        assert_eq!(
            restarted.load_platform("gradescope", "shared_id").unwrap(),
            Some(gs_cred.clone())
        );
        assert_eq!(
            restarted.load_platform("github", "gh_1").unwrap(),
            Some(gh_cred.clone())
        );
        assert_eq!(
            restarted.load_platform("ed_discussion", "ed_1").unwrap(),
            Some(ed_cred.clone())
        );

        // Deleting external platform credentials leaves Canvas intact, and vice versa.
        restarted
            .delete_platform("gradescope", "shared_id")
            .unwrap();
        assert!(restarted
            .load_platform("gradescope", "shared_id")
            .unwrap()
            .is_none());
        assert_eq!(
            restarted.load("shared_id").unwrap(),
            Some(canvas_cred.clone())
        );

        restarted.delete("shared_id").unwrap();
        assert!(restarted.load("shared_id").unwrap().is_none());
        assert_eq!(
            restarted.load_platform("github", "gh_1").unwrap(),
            Some(gh_cred)
        );
        assert_eq!(
            restarted.load_platform("ed_discussion", "ed_1").unwrap(),
            Some(ed_cred)
        );
        assert!(file_path.exists());

        restarted.delete_platform("github", "gh_1").unwrap();
        restarted.delete_platform("ed_discussion", "ed_1").unwrap();
        assert!(!file_path.exists());
    }

    #[test]
    fn memory_credential_store_platform_helpers_isolate_namespaces() {
        let store = MemoryCredentialStore::new();
        let canvas = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.school.edu".into(),
            token: "canvas-tok".into(),
        };
        let gh = StoredCredential::PersonalAccessToken {
            base_url: "https://github.com".into(),
            token: "gh-tok".into(),
        };

        store.save("acct_1", &canvas).unwrap();
        store.save_platform("github", "acct_1", &gh).unwrap();

        assert_eq!(store.len(), 2);
        assert_eq!(store.load("acct_1").unwrap(), Some(canvas.clone()));
        assert_eq!(store.load_platform("github", "acct_1").unwrap(), Some(gh));
        assert!(store
            .load_platform("gradescope", "acct_1")
            .unwrap()
            .is_none());

        store.delete_platform("github", "acct_1").unwrap();
        assert_eq!(store.len(), 1);
        assert_eq!(store.load("acct_1").unwrap(), Some(canvas));
        assert!(store.load_platform("github", "acct_1").unwrap().is_none());
    }

    #[test]
    fn encrypted_store_roundtrips_google_oauth_and_client_config_without_plaintext_leak() {
        let dir = TempDir::new().unwrap();
        let file_path = dir.path().join(ENCRYPTED_CREDENTIALS_FILENAME);
        let backend = Arc::new(MockMasterKeyBackend::new());
        let store = EncryptedCredentialStore::with_backend(file_path.clone(), backend.clone());

        let oauth = StoredCredential::GoogleOAuth {
            access_token: "ya29.test-encrypted-access-token".into(),
            refresh_token: "1//test-encrypted-refresh-token".into(),
            expires_at: Some("2026-12-01T23:59:59Z".into()),
            scopes: vec![
                "https://www.googleapis.com/auth/notebook".into(),
                "openid".into(),
                "email".into(),
            ],
            email: "student@gmail.com".into(),
        };
        let client_cfg = StoredCredential::GoogleOAuthClientConfig {
            client_id: "test-custom-client-id-99".into(),
            client_secret: "test-custom-secret-do-not-expose".into(),
            quota_project_id: Some("my-quota-proj".into()),
        };

        store
            .save_platform("gemini_notebook", "acct_gmail_1", &oauth)
            .unwrap();
        store
            .save_platform("gemini_notebook_oauth_client", "default", &client_cfg)
            .unwrap();

        // Ciphertext on disk must never contain any raw secret
        let raw_disk = fs::read(&file_path).unwrap();
        let disk_lossy = String::from_utf8_lossy(&raw_disk);
        assert!(!disk_lossy.contains("ya29.test-encrypted-access-token"));
        assert!(!disk_lossy.contains("1//test-encrypted-refresh-token"));
        assert!(!disk_lossy.contains("test-custom-secret-do-not-expose"));

        // Debug representation must redact all tokens and secrets
        let debug_out = format!("{oauth:?} {client_cfg:?}");
        assert!(!debug_out.contains("ya29.test-encrypted-access-token"));
        assert!(!debug_out.contains("1//test-encrypted-refresh-token"));
        assert!(!debug_out.contains("test-custom-secret-do-not-expose"));

        // Fresh store instance decrypts identically
        let reopened = EncryptedCredentialStore::with_backend(file_path, backend);
        assert_eq!(
            reopened
                .load_platform("gemini_notebook", "acct_gmail_1")
                .unwrap(),
            Some(oauth)
        );
        assert_eq!(
            reopened
                .load_platform("gemini_notebook_oauth_client", "default")
                .unwrap(),
            Some(client_cfg)
        );
    }

    #[test]
    fn dev_file_master_key_backend_roundtrips_and_ignores_legacy_keys() {
        let dir = TempDir::new().unwrap();
        let key_path = dir.path().join(DEV_MASTER_KEY_FILENAME);
        let backend = DevFileMasterKeyBackend::new(key_path.clone());

        assert_eq!(backend.key_path(), key_path.as_path());
        assert!(backend.get_secret(MASTER_KEY_ENTRY).unwrap().is_none());
        assert!(backend.get_secret("institution:school").unwrap().is_none());

        let sample_hex = "a".repeat(64);
        backend.set_secret(MASTER_KEY_ENTRY, &sample_hex).unwrap();
        assert!(key_path.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert_eq!(
            backend
                .get_secret(MASTER_KEY_ENTRY)
                .unwrap()
                .map(|z| z.to_string()),
            Some(sample_hex.clone())
        );

        // Non-master keys must never read, overwrite, or delete the dev master key file.
        assert!(backend.get_secret("institution:school").unwrap().is_none());
        assert!(backend
            .set_secret("institution:school", "should_not_write")
            .is_err());
        backend.delete_secret("institution:school").unwrap();
        assert!(key_path.exists());
        assert_eq!(
            backend
                .get_secret(MASTER_KEY_ENTRY)
                .unwrap()
                .map(|z| z.to_string()),
            Some(sample_hex)
        );

        // Whitespace-only file is treated as absent.
        fs::write(&key_path, "  \n\t ").unwrap();
        assert!(backend.get_secret(MASTER_KEY_ENTRY).unwrap().is_none());

        // Deleting master key removes the file and is idempotent.
        backend.delete_secret(MASTER_KEY_ENTRY).unwrap();
        assert!(!key_path.exists());
        backend.delete_secret(MASTER_KEY_ENTRY).unwrap();
    }

    #[test]
    fn dev_file_encrypted_credential_store_persists_across_restarts_without_plaintext_leak() {
        let dir = TempDir::new().unwrap();
        let creds_path = dir.path().join(DEV_ENCRYPTED_CREDENTIALS_FILENAME);
        let key_path = dir.path().join(DEV_MASTER_KEY_FILENAME);

        let store = EncryptedCredentialStore::new_dev_file(creds_path.clone(), key_path.clone());
        let canvas_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://canvas.example.edu".into(),
            token: "dev-secret-canvas-token-12345".into(),
        };
        let gh_cred = StoredCredential::PersonalAccessToken {
            base_url: "https://github.com".into(),
            token: "ghp_dev_secret_token_67890".into(),
        };

        store.save("school_1", &canvas_cred).unwrap();
        store.save_platform("github", "acct_1", &gh_cred).unwrap();

        assert!(creds_path.exists());
        assert!(key_path.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let creds_mode = fs::metadata(&creds_path).unwrap().permissions().mode() & 0o777;
            let key_mode = fs::metadata(&key_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(creds_mode, 0o600);
            assert_eq!(key_mode, 0o600);
        }

        // Ciphertext on disk must not contain plaintext tokens.
        let disk_bytes = fs::read(&creds_path).unwrap();
        let disk_lossy = String::from_utf8_lossy(&disk_bytes);
        assert!(!disk_lossy.contains("dev-secret-canvas-token-12345"));
        assert!(!disk_lossy.contains("ghp_dev_secret_token_67890"));

        // Reopen with a fresh store instance (simulating app restart / cargo rebuild).
        let restarted =
            EncryptedCredentialStore::new_dev_file(creds_path.clone(), key_path.clone());
        assert_eq!(restarted.load("school_1").unwrap(), Some(canvas_cred));
        assert_eq!(
            restarted.load_platform("github", "acct_1").unwrap(),
            Some(gh_cred.clone())
        );

        // Deleting Canvas credential must keep dev-master.key intact so platform creds still decrypt.
        restarted.delete("school_1").unwrap();
        assert!(key_path.exists());
        assert!(restarted.load("school_1").unwrap().is_none());
        assert_eq!(
            restarted.load_platform("github", "acct_1").unwrap(),
            Some(gh_cred)
        );

        // Deleting the last credential removes credentials.dev.enc cleanly.
        restarted.delete_platform("github", "acct_1").unwrap();
        assert!(!creds_path.exists());
    }
}
