//! Encrypted multi-device sync.
//!
//! The whole vault content (projects, items, deletions, shared settings) is
//! serialized, sealed with the master key and written as one envelope file to a
//! remote: the hidden Google Drive app folder, or any folder a sync client
//! (Google Drive for desktop, OneDrive, Dropbox…) mirrors. Remote never sees
//! plaintext; only the KDF parameters, salt and vault id are readable — and since
//! format v2 they are bound to the ciphertext as associated data, so they cannot
//! be altered without the file failing to open.
//!
//! Merge is per record, last-writer-wins on `updated_at`, with tombstones for
//! deletions. Duplicate / conflict copies of the sync file are merged and removed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use zeroize::Zeroizing;

use crate::AppState;
use crate::crypto::KdfParams;
use crate::error::{AppError, AppResult, other};
use crate::gdrive::{self, OAuthClient};
use crate::model::{Item, Project, Tombstone, now_ms};
use crate::vault::{self, Vault};

pub const FILE_PREFIX: &str = "devhub-sync";
pub const FILE_NAME: &str = "devhub-sync.dhv";
const FORMAT: &str = "devhub-sync";
/// v1: AAD = vault id only. v2: AAD = the whole header (see [`Envelope::aad`]).
const VERSION: u32 = 2;
const TOMBSTONE_TTL_MS: i64 = 180 * 24 * 3600 * 1000;
const META_CONFIG: &str = "sync";
const SECRET_REFRESH: &str = "gdrive_refresh";

// ---------- data ----------

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Shared {
    pub sections: Vec<String>,
    pub groups: Vec<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncData {
    pub device: String,
    pub written_at: i64,
    pub projects: Vec<Project>,
    pub items: Vec<Item>,
    pub tombstones: Vec<Tombstone>,
    pub shared: Shared,
}

impl SyncData {
    pub fn normalize(&mut self) {
        self.projects.sort_by(|a, b| a.id.cmp(&b.id));
        self.items.sort_by(|a, b| a.id.cmp(&b.id));
        self.tombstones.sort_by(|a, b| a.id.cmp(&b.id));
        for i in &mut self.items {
            crate::kinds::lock_secret_fields(i);
            for f in &mut i.fields {
                f.has_value = false;
            }
        }
    }

    /// Content hash ignoring who wrote it and when.
    pub fn fingerprint(&self) -> String {
        let bytes =
            serde_json::to_vec(&(&self.projects, &self.items, &self.tombstones, &self.shared))
                .unwrap_or_default();
        data_encoding::HEXLOWER.encode(&Sha256::digest(&bytes))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub format: String,
    pub version: u32,
    pub vault_id: String,
    pub key_epoch: i64,
    pub kdf: KdfParams,
    pub salt: String,
    pub payload: String,
}

impl Envelope {
    /// Header of a new envelope (current format); seal with [`Envelope::aad`], then [`Envelope::set_payload`].
    pub fn new(vault_id: String, key_epoch: i64, kdf: KdfParams, salt: &[u8]) -> Self {
        Self {
            format: FORMAT.into(),
            version: VERSION,
            vault_id,
            key_epoch,
            kdf,
            salt: B64.encode(salt),
            payload: String::new(),
        }
    }

    pub fn set_payload(&mut self, payload: &[u8]) {
        self.payload = B64.encode(payload);
    }

    /// Associated data the payload is sealed with. From v2 it covers every header
    /// field, so a tampered salt / KDF cost / key epoch / version fails authentication
    /// instead of silently steering key derivation or which side wins a password change.
    pub fn aad(&self) -> AppResult<Vec<u8>> {
        if self.version < 2 {
            return Ok(format!("devhub-sync:{}", self.vault_id).into_bytes());
        }
        Ok(serde_json::to_vec(&(
            &self.format,
            self.version,
            &self.vault_id,
            self.key_epoch,
            self.kdf.m_kib,
            self.kdf.t,
            self.kdf.p,
            &self.salt,
        ))?)
    }

    pub fn parse(bytes: &[u8]) -> AppResult<Self> {
        let env: Envelope = serde_json::from_slice(bytes).map_err(|_| {
            AppError::Invalid("file đồng bộ hỏng hoặc không phải của DevHub".into())
        })?;
        if env.format != FORMAT {
            return Err(AppError::Invalid(
                "file đồng bộ không phải của DevHub".into(),
            ));
        }
        if env.version > VERSION {
            return Err(AppError::Invalid(
                "file đồng bộ được tạo bởi DevHub mới hơn — hãy cập nhật app".into(),
            ));
        }
        Ok(env)
    }

    pub fn to_bytes(&self) -> AppResult<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    pub fn salt_bytes(&self) -> AppResult<Vec<u8>> {
        B64.decode(&self.salt).map_err(|_| AppError::Crypto)
    }

    pub fn payload_bytes(&self) -> AppResult<Vec<u8>> {
        B64.decode(&self.payload).map_err(|_| AppError::Crypto)
    }
}

// ---------- merge ----------

fn pick_newer<T: Clone + Serialize>(a: &T, b: &T, ts: impl Fn(&T) -> i64) -> T {
    match ts(a).cmp(&ts(b)) {
        std::cmp::Ordering::Greater => a.clone(),
        std::cmp::Ordering::Less => b.clone(),
        // Same timestamp, different content: pick deterministically so every device converges.
        std::cmp::Ordering::Equal => {
            let sa = serde_json::to_string(a).unwrap_or_default();
            let sb = serde_json::to_string(b).unwrap_or_default();
            if sa >= sb { a.clone() } else { b.clone() }
        }
    }
}

fn union<T: Clone + Serialize>(
    a: &[T],
    b: &[T],
    id: impl Fn(&T) -> &str,
    ts: impl Fn(&T) -> i64 + Copy,
) -> HashMap<String, T> {
    let mut out: HashMap<String, T> = HashMap::new();
    for x in a.iter().chain(b) {
        let merged = match out.get(id(x)) {
            Some(cur) => pick_newer(cur, x, ts),
            None => x.clone(),
        };
        out.insert(id(x).to_string(), merged);
    }
    out
}

/// Merge two replicas. Commutative, so every device ends with the same state.
pub fn merge(a: &SyncData, b: &SyncData, now: i64) -> SyncData {
    let mut tombs: HashMap<String, Tombstone> = HashMap::new();
    for t in a.tombstones.iter().chain(&b.tombstones) {
        let e = tombs.entry(t.id.clone()).or_insert_with(|| t.clone());
        if t.deleted_at > e.deleted_at {
            *e = t.clone();
        }
    }

    let mut projects = union(
        &a.projects,
        &b.projects,
        |p| p.id.as_str(),
        |p| p.updated_at,
    );
    projects.retain(|id, p| match tombs.get(id) {
        Some(t) if t.deleted_at >= p.updated_at => false,
        Some(_) => {
            tombs.remove(id);
            true
        }
        None => true,
    });

    let mut items = union(&a.items, &b.items, |i| i.id.as_str(), |i| i.updated_at);
    items.retain(|id, i| match tombs.get(id) {
        Some(t) if t.deleted_at >= i.updated_at => false,
        Some(_) => {
            tombs.remove(id);
            true
        }
        None => true,
    });
    // Items whose owning project is gone go with it.
    let orphans: Vec<String> = items
        .values()
        .filter(|i| !projects.contains_key(&i.project_id))
        .map(|i| i.id.clone())
        .collect();
    for id in orphans {
        items.remove(&id);
        let deleted_at = tombs.values().map(|t| t.deleted_at).max().unwrap_or(now);
        tombs.insert(
            id.clone(),
            Tombstone {
                id,
                kind: "item".into(),
                deleted_at,
            },
        );
    }
    let project_ids: HashSet<String> = projects.keys().cloned().collect();
    for i in items.values_mut() {
        i.linked_project_ids.retain(|p| project_ids.contains(p));
    }
    tombs.retain(|_, t| now - t.deleted_at < TOMBSTONE_TTL_MS);

    let shared = if a.shared.updated_at >= b.shared.updated_at {
        a.shared.clone()
    } else {
        b.shared.clone()
    };
    let mut out = SyncData {
        device: a.device.clone(),
        written_at: now,
        projects: projects.into_values().collect(),
        items: items.into_values().collect(),
        tombstones: tombs.into_values().collect(),
        shared,
    };
    out.normalize();
    out
}

// ---------- config & status ----------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    None,
    Folder,
    Gdrive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncConfig {
    pub provider: Provider,
    pub folder: String,
    pub client_id: String,
    /// Google "Desktop app" OAuth clients are public clients: this value is not confidential.
    pub client_secret: String,
    pub account: String,
    pub auto: bool,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            provider: Provider::None,
            folder: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
            account: String::new(),
            auto: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub provider: Provider,
    pub folder: String,
    pub client_id: String,
    pub has_client_secret: bool,
    pub account: String,
    pub auto: bool,
    pub connected: bool,
    pub syncing: bool,
    pub last_sync_at: i64,
    pub last_error: Option<String>,
    pub needs_password: bool,
    pub remote_device: Option<String>,
    pub pending_changes: bool,
    /// The master password is below the strength policy: the sync file is exposed to
    /// offline guessing by whoever can read the remote.
    pub weak_password: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub changed_local: bool,
    pub pushed: bool,
    pub merged_files: usize,
    pub adopted_remote_key: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProbe {
    pub found: bool,
    pub files: usize,
    pub modified: Option<String>,
}

#[derive(Default)]
struct RunState {
    syncing: bool,
    last_sync_at: i64,
    last_attempt_at: i64,
    last_error: Option<String>,
    needs_password: bool,
    remote_device: Option<String>,
}

#[derive(Default)]
pub struct SyncManager {
    run_lock: tokio::sync::Mutex<()>,
    state: Mutex<RunState>,
    token: Mutex<Option<(String, Instant)>>,
    /// Refresh token obtained before the vault exists (restore on a new device).
    pending_refresh: Mutex<Option<Zeroizing<String>>>,
}

pub fn load_config(vault: &Vault) -> SyncConfig {
    vault
        .store()
        .get_meta(META_CONFIG)
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save_config(vault: &Vault, cfg: &SyncConfig) -> AppResult<()> {
    vault
        .store()
        .set_meta(META_CONFIG, &serde_json::to_vec(cfg)?)
}

/// Candidate folders that desktop sync clients mirror to the cloud.
pub fn detect_folders() -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |p: PathBuf| {
        if p.is_dir() {
            out.push(p.join("DevHub").to_string_lossy().into_owned());
        }
    };
    for letter in b'D'..=b'Z' {
        let root = format!("{}:\\", letter as char);
        for name in ["My Drive", "Drive của tôi", "Mon Drive", "Meine Ablage"] {
            push(Path::new(&root).join(name));
        }
    }
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        push(home.join("Google Drive"));
        push(home.join("My Drive"));
        push(home.join("Dropbox"));
    }
    for var in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(p) = std::env::var_os(var) {
            push(PathBuf::from(p));
        }
    }
    out.dedup();
    out
}

// ---------- remotes ----------

struct RemoteFile {
    handle: String,
    name: String,
    data: Vec<u8>,
}

enum Remote {
    Folder(PathBuf),
    Drive(String),
}

impl Remote {
    async fn fetch(&self) -> AppResult<Vec<RemoteFile>> {
        match self {
            Remote::Folder(dir) => {
                let mut out = Vec::new();
                if !dir.is_dir() {
                    return Ok(out);
                }
                for e in std::fs::read_dir(dir)? {
                    let e = e?;
                    let name = e.file_name().to_string_lossy().into_owned();
                    if name.starts_with(FILE_PREFIX) && name.ends_with(".dhv") && e.path().is_file()
                    {
                        out.push(RemoteFile {
                            handle: e.path().to_string_lossy().into_owned(),
                            data: std::fs::read(e.path())?,
                            name,
                        });
                    }
                }
                // Main file first.
                out.sort_by_key(|f| f.name != FILE_NAME);
                Ok(out)
            }
            Remote::Drive(token) => {
                let mut out = Vec::new();
                for f in gdrive::list(token, FILE_PREFIX).await? {
                    let data = gdrive::download(token, &f.id).await?;
                    out.push(RemoteFile {
                        handle: f.id,
                        name: f.name,
                        data,
                    });
                }
                out.sort_by_key(|f| f.name != FILE_NAME);
                Ok(out)
            }
        }
    }

    /// Write `data` as the single sync file and remove duplicates.
    async fn store(&self, existing: &[RemoteFile], data: &[u8]) -> AppResult<()> {
        match self {
            Remote::Folder(dir) => {
                std::fs::create_dir_all(dir)?;
                let target = dir.join(FILE_NAME);
                let tmp = dir.join(format!("{FILE_NAME}.tmp"));
                std::fs::write(&tmp, data)?;
                std::fs::rename(&tmp, &target)?;
                for f in existing {
                    if Path::new(&f.handle) != target {
                        let _ = std::fs::remove_file(&f.handle);
                    }
                }
                Ok(())
            }
            Remote::Drive(token) => {
                let main = existing.iter().find(|f| f.name == FILE_NAME);
                gdrive::upload(token, main.map(|f| f.handle.as_str()), FILE_NAME, data).await?;
                for f in existing {
                    if main.is_none_or(|m| m.handle != f.handle) {
                        let _ = gdrive::delete(token, &f.handle).await;
                    }
                }
                Ok(())
            }
        }
    }
}

fn oauth_client(cfg: &SyncConfig) -> OAuthClient {
    OAuthClient {
        client_id: cfg.client_id.clone(),
        client_secret: cfg.client_secret.clone(),
    }
}

impl SyncManager {
    pub fn status(&self, vault: &Vault) -> SyncStatus {
        let cfg = load_config(vault);
        let connected = match cfg.provider {
            Provider::None => false,
            Provider::Folder => !cfg.folder.trim().is_empty(),
            Provider::Gdrive => {
                self.pending_refresh
                    .lock()
                    .map(|p| p.is_some())
                    .unwrap_or(false)
                    || vault.local_secret(SECRET_REFRESH).ok().flatten().is_some()
                    || (!vault.is_unlocked() && !cfg.account.is_empty())
            }
        };
        let st = self.state.lock();
        let (syncing, last_sync_at, last_error, needs_password, remote_device) = match &st {
            Ok(s) => (
                s.syncing,
                s.last_sync_at,
                s.last_error.clone(),
                s.needs_password,
                s.remote_device.clone(),
            ),
            Err(_) => (false, 0, None, false, None),
        };
        SyncStatus {
            provider: cfg.provider,
            folder: cfg.folder,
            client_id: cfg.client_id,
            has_client_secret: !cfg.client_secret.is_empty(),
            account: cfg.account,
            auto: cfg.auto,
            connected,
            syncing,
            last_sync_at,
            last_error,
            needs_password,
            remote_device,
            pending_changes: vault.pending_change_at() > 0,
            weak_password: vault.weak_password(),
        }
    }

    pub fn reset_token(&self) {
        if let Ok(mut t) = self.token.lock() {
            *t = None;
        }
        if let Ok(mut s) = self.state.lock() {
            s.needs_password = false;
            s.last_error = None;
        }
    }

    async fn drive_token(&self, vault: &Vault, cfg: &SyncConfig) -> AppResult<String> {
        if let Ok(t) = self.token.lock()
            && let Some((tok, until)) = t.as_ref()
            && *until > Instant::now()
        {
            return Ok(tok.clone());
        }
        let pending = self
            .pending_refresh
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(|z| z.to_string()));
        let refresh = match pending {
            Some(r) => r,
            None => vault
                .local_secret(SECRET_REFRESH)?
                .ok_or_else(|| AppError::Denied("chưa kết nối Google Drive".into()))?,
        };
        let (tok, expires) = gdrive::refresh(&oauth_client(cfg), &refresh).await?;
        if let Ok(mut t) = self.token.lock() {
            *t = Some((
                tok.clone(),
                Instant::now() + Duration::from_secs(expires.saturating_sub(120)),
            ));
        }
        Ok(tok)
    }

    async fn remote(&self, vault: &Vault, cfg: &SyncConfig) -> AppResult<Remote> {
        match cfg.provider {
            Provider::None => Err(AppError::Invalid("chưa cấu hình đồng bộ".into())),
            Provider::Folder => {
                let f = cfg.folder.trim();
                if f.is_empty() {
                    return Err(AppError::Invalid("chưa chọn thư mục đồng bộ".into()));
                }
                Ok(Remote::Folder(PathBuf::from(f)))
            }
            Provider::Gdrive => Ok(Remote::Drive(self.drive_token(vault, cfg).await?)),
        }
    }

    /// Browser consent, then remember the refresh token (sealed if the vault is unlocked).
    pub async fn connect_gdrive(
        &self,
        app: &AppHandle,
        vault: &Vault,
        client_id: String,
        client_secret: String,
    ) -> AppResult<()> {
        let client = OAuthClient {
            client_id: client_id.trim().into(),
            client_secret: client_secret.trim().into(),
        };
        let tokens = gdrive::authorize(&client, |url| {
            tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| other(e.to_string()))
        })
        .await?;
        let account = gdrive::account_email(&tokens.access_token)
            .await
            .unwrap_or_default();
        if vault.is_unlocked() {
            vault.set_local_secret(SECRET_REFRESH, Some(&tokens.refresh_token))?;
        } else if let Ok(mut p) = self.pending_refresh.lock() {
            *p = Some(Zeroizing::new(tokens.refresh_token.clone()));
        }
        if let Ok(mut t) = self.token.lock() {
            *t = Some((
                tokens.access_token,
                Instant::now() + Duration::from_secs(tokens.expires_in.saturating_sub(120)),
            ));
        }
        let mut cfg = load_config(vault);
        cfg.provider = Provider::Gdrive;
        cfg.client_id = client.client_id;
        cfg.client_secret = client.client_secret;
        cfg.account = account;
        save_config(vault, &cfg)?;
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.set_focus();
        }
        self.set_state(|s| {
            s.needs_password = false;
            s.last_error = None;
        });
        Ok(())
    }

    pub fn disconnect_gdrive(&self, vault: &Vault) -> AppResult<()> {
        if vault.is_unlocked() {
            vault.set_local_secret(SECRET_REFRESH, None)?;
        }
        if let Ok(mut p) = self.pending_refresh.lock() {
            *p = None;
        }
        self.reset_token();
        let mut cfg = load_config(vault);
        cfg.account.clear();
        if cfg.provider == Provider::Gdrive {
            cfg.provider = Provider::None;
        }
        save_config(vault, &cfg)
    }

    /// Persist a refresh token obtained before unlock (after a restore).
    pub fn persist_pending(&self, vault: &Vault) {
        let pending = self.pending_refresh.lock().ok().and_then(|mut p| p.take());
        if let Some(r) = pending {
            let _ = vault.set_local_secret(SECRET_REFRESH, Some(&r));
        }
    }

    pub async fn probe(&self, vault: &Vault) -> AppResult<RemoteProbe> {
        let cfg = load_config(vault);
        let files = self.remote(vault, &cfg).await?.fetch().await?;
        let modified = match cfg.provider {
            Provider::Folder => std::fs::metadata(Path::new(cfg.folder.trim()).join(FILE_NAME))
                .and_then(|m| m.modified())
                .ok()
                .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339()),
            _ => None,
        };
        Ok(RemoteProbe {
            found: !files.is_empty(),
            files: files.len(),
            modified,
        })
    }

    /// New device: build the vault from the remote copy.
    pub async fn restore(&self, vault: &std::sync::Arc<Vault>, password: String) -> AppResult<()> {
        let _g = self.run_lock.lock().await;
        let cfg = load_config(vault);
        let files = self.remote(vault, &cfg).await?.fetch().await?;
        let main = files
            .first()
            .ok_or_else(|| AppError::NotFound("không có bản đồng bộ nào".into()))?;
        let env = Envelope::parse(&main.data)?;
        let v = vault.clone();
        tauri::async_runtime::spawn_blocking(move || v.restore_from(&env, &password))
            .await
            .map_err(|e| other(e.to_string()))??;
        self.persist_pending(vault);
        Ok(())
    }

    fn set_state(&self, f: impl FnOnce(&mut RunState)) {
        if let Ok(mut s) = self.state.lock() {
            f(&mut s);
        }
    }

    /// Whether the background loop should sync now.
    pub fn due(&self, vault: &Vault) -> bool {
        let cfg = load_config(vault);
        if cfg.provider == Provider::None || !cfg.auto || !vault.is_unlocked() {
            return false;
        }
        let now = now_ms();
        let pending = vault.pending_change_at();
        let Ok(s) = self.state.lock() else {
            return false;
        };
        if s.syncing || s.needs_password {
            return false;
        }
        if s.last_error.is_some() && now - s.last_attempt_at < 120_000 {
            return false;
        }
        (pending > 0 && now - pending > 4_000) || now - s.last_sync_at > 5 * 60_000
    }

    pub async fn sync_now(
        &self,
        app: &AppHandle,
        vault: &std::sync::Arc<Vault>,
        password: Option<String>,
    ) -> AppResult<SyncReport> {
        let _g = self.run_lock.lock().await;
        let started = now_ms();
        self.set_state(|s| {
            s.syncing = true;
            s.last_attempt_at = started;
        });
        let _ = app.emit("sync-status", ());
        let res = self.sync_inner(vault, password, started).await;
        self.set_state(|s| {
            s.syncing = false;
            match &res {
                Ok(_) => {
                    s.last_sync_at = now_ms();
                    s.last_error = None;
                    s.needs_password = false;
                }
                Err(AppError::SyncPassword) => s.needs_password = true,
                Err(e) => s.last_error = Some(e.to_string()),
            }
        });
        if let Ok(r) = &res
            && r.changed_local
        {
            let _ = app.emit("vault-changed", ());
        }
        let _ = app.emit("sync-status", ());
        res
    }

    async fn sync_inner(
        &self,
        vault: &std::sync::Arc<Vault>,
        password: Option<String>,
        started: i64,
    ) -> AppResult<SyncReport> {
        if !vault.is_unlocked() {
            return Err(AppError::Locked);
        }
        let cfg = load_config(vault);
        let remote = self.remote(vault, &cfg).await?;
        let files = remote.fetch().await?;
        let mut report = SyncReport {
            merged_files: files.len(),
            ..Default::default()
        };

        let mut remotes: Vec<SyncData> = Vec::new();
        let mut needs_push = files.len() != 1;
        for f in &files {
            let env = match Envelope::parse(&f.data) {
                Ok(e) => e,
                // A broken duplicate must not block sync; a broken main file must.
                Err(e) if f.name != FILE_NAME => {
                    eprintln!("[devhub] skip sync file {}: {e}", f.name);
                    continue;
                }
                Err(e) => return Err(e),
            };
            // Rewrite older formats (e.g. v1, unauthenticated header) even when nothing changed.
            if env.version < VERSION {
                needs_push = true;
            }
            let data = match vault.open_envelope(&env)? {
                Some(d) => {
                    // Sealed with a key replaced this session: re-seal with the current one.
                    if env.key_epoch != vault.key_epoch()? {
                        needs_push = true;
                    }
                    d
                }
                None => {
                    let pw = password.clone().ok_or(AppError::SyncPassword)?;
                    let env2 = env.clone();
                    let (key, d) = tauri::async_runtime::spawn_blocking(move || {
                        vault::open_envelope_with_password(&env2, &pw)
                    })
                    .await
                    .map_err(|e| other(e.to_string()))??;
                    let older_same_vault =
                        env.vault_id == vault.vault_id()? && env.key_epoch < vault.key_epoch()?;
                    if !older_same_vault {
                        vault.adopt_envelope_key(&env, key)?;
                        if let Some(pw) = &password {
                            vault.note_password(pw);
                        }
                        report.adopted_remote_key = true;
                    }
                    needs_push = true;
                    d
                }
            };
            if f.name == FILE_NAME {
                self.set_state(|s| s.remote_device = Some(data.device.clone()));
            }
            remotes.push(data);
        }

        let local = vault.export_sync()?;
        let mut merged = local.clone();
        for r in &remotes {
            merged = merge(&merged, r, now_ms());
        }
        let merged_fp = merged.fingerprint();
        if remotes.first().is_none_or(|r| r.fingerprint() != merged_fp) {
            needs_push = true;
        }
        if local.fingerprint() != merged_fp {
            report.changed_local = vault.apply_sync(&merged)?;
        }
        if needs_push {
            merged.device = local.device.clone();
            merged.written_at = now_ms();
            let bytes = vault.seal_envelope(&merged)?;
            remote.store(&files, &bytes).await?;
            report.pushed = true;
        }
        vault.clear_dirty(started);
        Ok(report)
    }
}

/// Background loop: push shortly after changes, pull every few minutes.
pub fn spawn_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let st = app.state::<AppState>();
            if st.sync.due(&st.vault) {
                let _ = st.sync.sync_now(&app, &st.vault, None).await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AgentPolicy, Field};

    fn project(id: &str, name: &str, ts: i64) -> Project {
        Project {
            id: id.into(),
            name: name.into(),
            group: String::new(),
            color: String::new(),
            description: String::new(),
            repo_path: String::new(),
            agent_policy: AgentPolicy::Ask,
            agent_notes: String::new(),
            pinned: false,
            archived: false,
            created_at: ts,
            updated_at: ts,
        }
    }

    fn item(id: &str, project_id: &str, title: &str, ts: i64) -> Item {
        Item {
            id: id.into(),
            project_id: project_id.into(),
            linked_project_ids: vec![],
            kind: "note".into(),
            title: title.into(),
            section: String::new(),
            tags: vec![],
            fields: vec![Field {
                key: "k".into(),
                label: String::new(),
                value: "v".into(),
                secret: true,
                ftype: String::new(),
                has_value: false,
            }],
            notes: String::new(),
            agent_hidden: false,
            favorite: false,
            created_at: ts,
            updated_at: ts,
        }
    }

    fn data(projects: Vec<Project>, items: Vec<Item>, tombstones: Vec<Tombstone>) -> SyncData {
        let mut d = SyncData {
            projects,
            items,
            tombstones,
            ..Default::default()
        };
        d.normalize();
        d
    }

    #[test]
    fn newer_record_wins_and_merge_is_commutative() {
        let a = data(
            vec![project("p1", "Old", 10), project("p2", "A only", 5)],
            vec![],
            vec![],
        );
        let b = data(
            vec![project("p1", "New", 20), project("p3", "B only", 7)],
            vec![],
            vec![],
        );
        let ab = merge(&a, &b, 100);
        let ba = merge(&b, &a, 100);
        assert_eq!(ab.fingerprint(), ba.fingerprint());
        let names: Vec<&str> = ab.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, vec!["New", "A only", "B only"]);
    }

    #[test]
    fn deletions_propagate_unless_edited_later() {
        let base = vec![project("p1", "P", 10)];
        let a = data(
            base.clone(),
            vec![
                item("i1", "p1", "keep", 10),
                item("i2", "p1", "edited later", 30),
            ],
            vec![],
        );
        let b = data(
            base,
            vec![],
            vec![
                Tombstone {
                    id: "i1".into(),
                    kind: "item".into(),
                    deleted_at: 20,
                },
                Tombstone {
                    id: "i2".into(),
                    kind: "item".into(),
                    deleted_at: 20,
                },
            ],
        );
        let m = merge(&a, &b, 100);
        let titles: Vec<&str> = m.items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, vec!["edited later"]);
        assert_eq!(m.tombstones.len(), 1);
        assert_eq!(m.tombstones[0].id, "i1");
    }

    #[test]
    fn deleting_a_project_removes_its_items() {
        let a = data(
            vec![project("p1", "P", 10)],
            vec![item("i1", "p1", "x", 10)],
            vec![],
        );
        let b = data(
            vec![],
            vec![],
            vec![Tombstone {
                id: "p1".into(),
                kind: "project".into(),
                deleted_at: 50,
            }],
        );
        let m = merge(&a, &b, 100);
        assert!(m.projects.is_empty());
        assert!(m.items.is_empty());
        assert!(m.tombstones.iter().any(|t| t.id == "i1"));
    }

    #[test]
    fn old_tombstones_are_pruned() {
        let a = data(
            vec![],
            vec![],
            vec![Tombstone {
                id: "x".into(),
                kind: "item".into(),
                deleted_at: 1,
            }],
        );
        let m = merge(&a, &SyncData::default(), TOMBSTONE_TTL_MS + 10);
        assert!(m.tombstones.is_empty());
    }
}
