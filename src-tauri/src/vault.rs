//! The unlocked, in-memory view of the encrypted store.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Instant;

use zeroize::Zeroize;

use crate::crypto::{self, KdfParams, MasterKey};
use crate::error::{AppError, AppResult, other};
use crate::model::{AuditEntry, CheckResult, Item, Project, Settings, Snapshot, Tombstone, now_ms};
use crate::store::Store;
use crate::sync::{Envelope, Shared, SyncData};

const VERIFIER: &[u8] = b"devhub-verifier-v1";
const SETTINGS_ID: &str = "settings";

pub struct Unlocked {
    key: MasterKey,
    /// Keys replaced during this session (salt, key), so a sync copy sealed with the
    /// previous password can still be merged right after a password change.
    old_keys: Vec<(Vec<u8>, MasterKey)>,
    pub projects: HashMap<String, Project>,
    pub items: HashMap<String, Item>,
    pub settings: Settings,
    pub checks: HashMap<String, CheckResult>,
}

impl Drop for Unlocked {
    fn drop(&mut self) {
        for item in self.items.values_mut() {
            for f in &mut item.fields {
                f.value.zeroize();
            }
            item.notes.zeroize();
        }
    }
}

impl Unlocked {
    pub fn project(&self, id: &str) -> AppResult<&Project> {
        self.projects
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("project {id}")))
    }

    pub fn item(&self, id: &str) -> AppResult<&Item> {
        self.items
            .get(id)
            .ok_or_else(|| AppError::NotFound(format!("item {id}")))
    }

    pub fn project_items(&self, project_id: &str) -> Vec<&Item> {
        let mut v: Vec<&Item> = self
            .items
            .values()
            .filter(|i| i.belongs_to(project_id))
            .collect();
        v.sort_by(|a, b| a.section.cmp(&b.section).then(a.title.cmp(&b.title)));
        v
    }

    /// Environment variables injected into terminals / runs for a project.
    pub fn project_env(&self, project_id: &str) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> = Vec::new();
        let mut cf_done = false;
        for item in self.project_items(project_id) {
            match item.kind.as_str() {
                "env" => {
                    for f in &item.fields {
                        let k = f.key.trim();
                        if is_env_name(k) && !f.value.is_empty() {
                            env.push((k.to_string(), f.value.clone()));
                        }
                    }
                }
                "cloudflare" if !cf_done => {
                    cf_done = true;
                    if let Some(t) = item.field("api_token") {
                        env.push(("CLOUDFLARE_API_TOKEN".into(), t.into()));
                    }
                    if let Some(a) = item.field("account_id") {
                        env.push(("CLOUDFLARE_ACCOUNT_ID".into(), a.into()));
                    }
                    if let (Some(k), Some(e)) = (item.field("api_key"), item.field("email")) {
                        env.push(("CLOUDFLARE_API_KEY".into(), k.into()));
                        env.push(("CLOUDFLARE_EMAIL".into(), e.into()));
                    }
                }
                _ => {}
            }
        }
        env.push((
            "DEVHUB_PROJECT".into(),
            self.projects
                .get(project_id)
                .map(|p| p.name.clone())
                .unwrap_or_default(),
        ));
        env
    }
}

pub fn is_env_name(k: &str) -> bool {
    !k.is_empty()
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !k.chars().next().is_some_and(|c| c.is_ascii_digit())
}

pub struct Vault {
    store: Store,
    inner: RwLock<Option<Unlocked>>,
    last_activity: Mutex<Instant>,
    /// ms timestamp of the latest change not yet pushed by sync (0 = nothing pending).
    last_change: AtomicI64,
    /// The master password used to open this session fails the current strength policy
    /// (vaults created before it existed). Memory only — never written to disk.
    weak_password: AtomicBool,
}

impl Vault {
    pub fn new(store: Store) -> Self {
        Self {
            store,
            inner: RwLock::new(None),
            last_activity: Mutex::new(Instant::now()),
            last_change: AtomicI64::new(0),
            weak_password: AtomicBool::new(false),
        }
    }

    fn mark_dirty(&self) {
        self.last_change.fetch_max(now_ms(), Ordering::SeqCst);
    }

    /// When the latest change not yet pushed by sync happened (0 = none).
    pub fn pending_change_at(&self) -> i64 {
        self.last_change.load(Ordering::SeqCst)
    }

    /// Called after a successful sync that started at `started` (ms); later changes stay pending.
    pub fn clear_dirty(&self, started: i64) {
        let cur = self.last_change.load(Ordering::SeqCst);
        if cur != 0 && cur <= started {
            let _ = self
                .last_change
                .compare_exchange(cur, 0, Ordering::SeqCst, Ordering::SeqCst);
        }
    }

    fn meta_string(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self
            .store
            .get_meta(key)?
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// Stable id of this vault across devices (created lazily for older vaults).
    pub fn vault_id(&self) -> AppResult<String> {
        if let Some(id) = self.meta_string("vault_id")? {
            return Ok(id);
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.store.set_meta("vault_id", id.as_bytes())?;
        Ok(id)
    }

    /// When the current master key was set (ms). Decides which side wins after a password change.
    pub fn key_epoch(&self) -> AppResult<i64> {
        Ok(self
            .meta_string("key_epoch")?
            .and_then(|s| s.parse().ok())
            .unwrap_or(0))
    }

    fn kdf_and_salt(&self) -> AppResult<(KdfParams, Vec<u8>)> {
        let params: KdfParams = serde_json::from_slice(
            &self
                .store
                .get_meta("kdf")?
                .ok_or(AppError::NotInitialized)?,
        )?;
        let salt = self
            .store
            .get_meta("salt")?
            .ok_or(AppError::NotInitialized)?;
        Ok((params, salt))
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn is_initialized(&self) -> AppResult<bool> {
        Ok(self.store.get_meta("verifier")?.is_some())
    }

    pub fn is_unlocked(&self) -> bool {
        self.inner.read().map(|g| g.is_some()).unwrap_or(false)
    }

    pub fn touch(&self) {
        if let Ok(mut t) = self.last_activity.lock() {
            *t = Instant::now();
        }
    }

    pub fn idle_secs(&self) -> u64 {
        self.last_activity
            .lock()
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0)
    }

    pub fn init(&self, password: &str) -> AppResult<()> {
        if self.is_initialized()? {
            return Err(AppError::AlreadyInitialized);
        }
        crate::password::require_strong(password)?;
        let params = KdfParams::default();
        let salt = crypto::random_bytes::<16>()?;
        let key = crypto::derive_key(password, &salt, &params)?;
        let verifier = key.seal(b"verifier", VERIFIER)?;
        let settings = Settings::default();
        self.store.set_meta("kdf", &serde_json::to_vec(&params)?)?;
        self.store.set_meta("salt", &salt)?;
        self.store
            .set_meta("vault_id", uuid::Uuid::new_v4().to_string().as_bytes())?;
        self.store
            .set_meta("key_epoch", now_ms().to_string().as_bytes())?;
        self.store.put_record(
            SETTINGS_ID,
            "settings",
            &key.seal_json(SETTINGS_ID, &settings)?,
        )?;
        self.store.set_meta("verifier", &verifier)?;
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        *guard = Some(Unlocked {
            key,
            old_keys: Vec::new(),
            projects: HashMap::new(),
            items: HashMap::new(),
            settings,
            checks: HashMap::new(),
        });
        drop(guard);
        self.touch();
        Ok(())
    }

    fn derive_existing(&self, password: &str) -> AppResult<MasterKey> {
        let verifier = self
            .store
            .get_meta("verifier")?
            .ok_or(AppError::NotInitialized)?;
        let (params, salt) = self.kdf_and_salt()?;
        let key = crypto::derive_key(password, &salt, &params)?;
        match key.open(b"verifier", &verifier) {
            Ok(v) if v.as_slice() == VERIFIER => Ok(key),
            _ => Err(AppError::WrongPassword),
        }
    }

    /// Secret fields are always locked in memory; persisting the migration is best-effort.
    /// A later unlock retries any records that could not be written.
    pub fn unlock(&self, password: &str) -> AppResult<()> {
        let key = self.derive_existing(password)?;
        self.note_password(password);
        let mut projects = HashMap::new();
        let mut items = HashMap::new();
        let mut checks = HashMap::new();
        let mut settings = Settings::default();
        for rec in self.store.all_records()? {
            match rec.kind.as_str() {
                "project" => {
                    let p: Project = key.open_json(&rec.id, &rec.blob)?;
                    projects.insert(p.id.clone(), p);
                }
                "item" => {
                    let i: Item = key.open_json(&rec.id, &rec.blob)?;
                    items.insert(i.id.clone(), i);
                }
                "settings" => settings = key.open_json(&rec.id, &rec.blob)?,
                "check" => {
                    let c: CheckResult = key.open_json(&rec.id, &rec.blob)?;
                    checks.insert(c.item_id.clone(), c);
                }
                _ => {}
            }
        }
        let mut changed_items = Vec::new();
        for (id, item) in &mut items {
            if crate::kinds::lock_secret_fields(item) {
                changed_items.push(id.clone());
            }
        }
        if !changed_items.is_empty() {
            self.mark_dirty();
            let migration: AppResult<Vec<(String, String, Vec<u8>)>> = changed_items
                .iter()
                .map(|id| {
                    let item = items
                        .get(id)
                        .ok_or_else(|| other("migrated item missing in memory"))?;
                    Ok((id.clone(), "item".to_string(), key.seal_json(id, item)?))
                })
                .collect();
            match migration {
                Ok(puts) => {
                    if let Err(error) = self.store.apply_batch(&puts, &[], &[], &[]) {
                        eprintln!(
                            "[devhub] could not persist secret-field lock for {} items: {error}",
                            changed_items.len()
                        );
                    }
                }
                Err(error) => {
                    eprintln!(
                        "[devhub] could not seal secret-field lock for {} items: {error}",
                        changed_items.len()
                    );
                }
            }
        }
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        *guard = Some(Unlocked {
            key,
            old_keys: Vec::new(),
            projects,
            items,
            settings,
            checks,
        });
        drop(guard);
        self.touch();
        Ok(())
    }

    pub fn lock(&self) {
        if let Ok(mut g) = self.inner.write() {
            *g = None;
        }
        self.weak_password.store(false, Ordering::SeqCst);
    }

    /// Remember whether `password` (now the master password) is below the strength policy.
    pub fn note_password(&self, password: &str) {
        self.weak_password
            .store(!crate::password::check(password).ok, Ordering::SeqCst);
    }

    /// The master password of the open session is weak (see [`crate::password`]).
    pub fn weak_password(&self) -> bool {
        self.is_unlocked() && self.weak_password.load(Ordering::SeqCst)
    }

    pub fn change_password(&self, old: &str, new: &str) -> AppResult<()> {
        crate::password::require_strong(new)?;
        self.derive_existing(old)?;
        let params = KdfParams::default();
        let salt = crypto::random_bytes::<16>()?;
        let new_key = crypto::derive_key(new, &salt, &params)?;
        let vault_id = self.vault_id()?;
        self.rekey(new_key, &params, &salt, now_ms(), &vault_id)?;
        self.note_password(new);
        self.mark_dirty();
        Ok(())
    }

    /// Re-seal every record with `new_key` and switch the vault's KDF metadata to it.
    fn rekey(
        &self,
        new_key: MasterKey,
        params: &KdfParams,
        salt: &[u8],
        epoch: i64,
        vault_id: &str,
    ) -> AppResult<()> {
        let (_, old_salt) = self.kdf_and_salt()?;
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        let u = guard.as_mut().ok_or(AppError::Locked)?;
        let mut records = Vec::new();
        for p in u.projects.values() {
            records.push((
                p.id.clone(),
                "project".to_string(),
                new_key.seal_json(&p.id, p)?,
            ));
        }
        for i in u.items.values() {
            records.push((
                i.id.clone(),
                "item".to_string(),
                new_key.seal_json(&i.id, i)?,
            ));
        }
        for c in u.checks.values() {
            let id = check_id(&c.item_id);
            records.push((id.clone(), "check".to_string(), new_key.seal_json(&id, c)?));
        }
        records.push((
            SETTINGS_ID.into(),
            "settings".into(),
            new_key.seal_json(SETTINGS_ID, &u.settings)?,
        ));
        for rec in self
            .store
            .all_records()?
            .into_iter()
            .filter(|r| r.kind == "local")
        {
            if let Ok(plain) = u.key.open(rec.id.as_bytes(), &rec.blob) {
                records.push((
                    rec.id.clone(),
                    "local".into(),
                    new_key.seal(rec.id.as_bytes(), &plain)?,
                ));
            }
        }
        let meta = vec![
            ("kdf", serde_json::to_vec(params)?),
            ("salt", salt.to_vec()),
            ("verifier", new_key.seal(b"verifier", VERIFIER)?),
            ("vault_id", vault_id.as_bytes().to_vec()),
            ("key_epoch", epoch.to_string().into_bytes()),
        ];
        self.store.rewrite_all(&meta, &records)?;
        let old = std::mem::replace(&mut u.key, new_key);
        u.old_keys.push((old_salt, old));
        Ok(())
    }

    /// Device-local secret (e.g. the Google Drive refresh token): sealed, never synced.
    pub fn local_secret(&self, name: &str) -> AppResult<Option<String>> {
        let id = format!("local:{name}");
        self.read(|u| match self.store.get_record(&id)? {
            Some(blob) => Ok(Some(
                String::from_utf8_lossy(&u.key.open(id.as_bytes(), &blob)?).into_owned(),
            )),
            None => Ok(None),
        })
    }

    pub fn set_local_secret(&self, name: &str, value: Option<&str>) -> AppResult<()> {
        let id = format!("local:{name}");
        self.read(|u| match value {
            Some(v) => {
                self.store
                    .put_record(&id, "local", &u.key.seal(id.as_bytes(), v.as_bytes())?)
            }
            None => self.store.delete_records(std::slice::from_ref(&id), &[]),
        })
    }

    pub fn read<T>(&self, f: impl FnOnce(&Unlocked) -> AppResult<T>) -> AppResult<T> {
        let guard = self.inner.read().map_err(|_| other("lock poisoned"))?;
        let u = guard.as_ref().ok_or(AppError::Locked)?;
        f(u)
    }

    fn write<T>(&self, f: impl FnOnce(&mut Unlocked) -> AppResult<T>) -> AppResult<T> {
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        let u = guard.as_mut().ok_or(AppError::Locked)?;
        f(u)
    }

    pub fn snapshot(&self) -> AppResult<Snapshot> {
        self.read(|u| {
            let mut projects: Vec<Project> = u.projects.values().cloned().collect();
            projects.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
            let items = u.items.values().map(Item::masked).collect();
            Ok(Snapshot {
                projects,
                items,
                settings: u.settings.clone(),
                checks: u.checks.values().cloned().collect(),
            })
        })
    }

    pub fn save_project(&self, mut p: Project) -> AppResult<Project> {
        if p.name.trim().is_empty() {
            return Err(AppError::Invalid("tên dự án trống".into()));
        }
        self.write(|u| {
            let now = now_ms();
            if p.id.is_empty() {
                p.id = uuid::Uuid::new_v4().to_string();
                p.created_at = now;
            } else if let Some(old) = u.projects.get(&p.id) {
                p.created_at = old.created_at;
            }
            p.updated_at = now;
            self.store
                .put_record(&p.id, "project", &u.key.seal_json(&p.id, &p)?)?;
            u.projects.insert(p.id.clone(), p.clone());
            Ok(p)
        })
        .inspect(|_| self.mark_dirty())
    }

    pub fn delete_project(&self, id: &str) -> AppResult<()> {
        self.write(|u| {
            let now = now_ms();
            let mut ids = vec![id.to_string()];
            let mut tombs = vec![Tombstone {
                id: id.to_string(),
                kind: "project".into(),
                deleted_at: now,
            }];
            let owned: Vec<String> = u
                .items
                .values()
                .filter(|i| i.project_id == id)
                .map(|i| i.id.clone())
                .collect();
            for iid in &owned {
                ids.push(iid.clone());
                ids.push(check_id(iid));
                tombs.push(Tombstone {
                    id: iid.clone(),
                    kind: "item".into(),
                    deleted_at: now,
                });
            }
            // Unlink from items owned by other projects.
            let mut relinked = Vec::new();
            for item in u.items.values_mut() {
                if item.linked_project_ids.iter().any(|p| p == id) {
                    item.linked_project_ids.retain(|p| p != id);
                    item.updated_at = now;
                    relinked.push(item.clone());
                }
            }
            for item in &relinked {
                self.store
                    .put_record(&item.id, "item", &u.key.seal_json(&item.id, item)?)?;
            }
            self.store.delete_records(&ids, &tombs)?;
            u.projects.remove(id);
            for iid in owned {
                u.items.remove(&iid);
                u.checks.remove(&iid);
            }
            if u.settings.active_project_id.as_deref() == Some(id) {
                u.settings.active_project_id = None;
                self.store.put_record(
                    SETTINGS_ID,
                    "settings",
                    &u.key.seal_json(SETTINGS_ID, &u.settings)?,
                )?;
            }
            Ok(())
        })
        .inspect(|_| self.mark_dirty())
    }

    pub fn save_item(&self, mut item: Item) -> AppResult<Item> {
        if item.title.trim().is_empty() {
            return Err(AppError::Invalid("tiêu đề trống".into()));
        }
        self.write(|u| {
            if !u.projects.contains_key(&item.project_id) {
                return Err(AppError::NotFound(format!("project {}", item.project_id)));
            }
            let now = now_ms();
            if item.id.is_empty() {
                item.id = uuid::Uuid::new_v4().to_string();
                item.created_at = now;
            } else if let Some(old) = u.items.get(&item.id) {
                item.created_at = old.created_at;
            }
            item.updated_at = now;
            item.linked_project_ids
                .retain(|p| p != &item.project_id && u.projects.contains_key(p));
            for f in &mut item.fields {
                f.has_value = false;
                f.key = f.key.trim().to_string();
            }
            item.fields.retain(|f| !f.key.is_empty());
            crate::kinds::lock_secret_fields(&mut item);
            self.store
                .put_record(&item.id, "item", &u.key.seal_json(&item.id, &item)?)?;
            u.items.insert(item.id.clone(), item.clone());
            Ok(item.masked())
        })
        .inspect(|_| self.mark_dirty())
    }

    pub fn delete_item(&self, id: &str) -> AppResult<()> {
        self.write(|u| {
            let tomb = Tombstone {
                id: id.to_string(),
                kind: "item".into(),
                deleted_at: now_ms(),
            };
            self.store
                .delete_records(&[id.to_string(), check_id(id)], &[tomb])?;
            u.items.remove(id);
            u.checks.remove(id);
            Ok(())
        })
        .inspect(|_| self.mark_dirty())
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) -> AppResult<Settings> {
        let mut shared_changed = false;
        let out = self.write(|u| {
            let before = (u.settings.sections.clone(), u.settings.groups.clone());
            let stamp = u.settings.shared_updated_at;
            f(&mut u.settings);
            u.settings.shared_updated_at = stamp;
            if before != (u.settings.sections.clone(), u.settings.groups.clone()) {
                u.settings.shared_updated_at = now_ms();
                shared_changed = true;
            }
            self.store.put_record(
                SETTINGS_ID,
                "settings",
                &u.key.seal_json(SETTINGS_ID, &u.settings)?,
            )?;
            Ok(u.settings.clone())
        })?;
        if shared_changed {
            self.mark_dirty();
        }
        Ok(out)
    }

    pub fn save_check(&self, c: CheckResult) -> AppResult<()> {
        self.write(|u| {
            let id = check_id(&c.item_id);
            self.store
                .put_record(&id, "check", &u.key.seal_json(&id, &c)?)?;
            u.checks.insert(c.item_id.clone(), c);
            Ok(())
        })
    }

    pub fn audit(&self, entry: AuditEntry) {
        let _ = self.read(|u| {
            let blob = u.key.seal_json("audit", &entry)?;
            self.store.append_audit(entry.ts, &blob)
        });
    }

    pub fn recent_audit(&self, limit: u32) -> AppResult<Vec<AuditEntry>> {
        self.read(|u| {
            let rows = self.store.recent_audit(limit)?;
            Ok(rows
                .into_iter()
                .filter_map(|(_, blob)| u.key.open_json("audit", &blob).ok())
                .collect())
        })
    }
}

// ---------- sync ----------

fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    matches!((serde_json::to_value(a), serde_json::to_value(b)), (Ok(x), Ok(y)) if x == y)
}

/// Open an envelope with a password (another device / an older key). Returns the key too.
pub fn open_envelope_with_password(
    env: &Envelope,
    password: &str,
) -> AppResult<(MasterKey, SyncData)> {
    let salt = env.salt_bytes()?;
    let key = crypto::derive_key(password, &salt, &env.kdf)?;
    let plain = key
        .open(&env.aad()?, &env.payload_bytes()?)
        .map_err(|_| AppError::WrongPassword)?;
    let data: SyncData = serde_json::from_slice(&plain)?;
    Ok((key, data))
}

impl Vault {
    /// Everything that travels between devices (full values, secrets included — the envelope is sealed).
    pub fn export_sync(&self) -> AppResult<SyncData> {
        let tombstones = self.store.all_tombstones()?;
        self.read(|u| {
            let mut data = SyncData {
                device: std::env::var("COMPUTERNAME").unwrap_or_default(),
                written_at: now_ms(),
                projects: u.projects.values().cloned().collect(),
                items: u.items.values().cloned().collect(),
                tombstones,
                shared: Shared {
                    sections: u.settings.sections.clone(),
                    groups: u.settings.groups.clone(),
                    updated_at: u.settings.shared_updated_at,
                },
            };
            data.normalize();
            Ok(data)
        })
    }

    pub fn seal_envelope(&self, data: &SyncData) -> AppResult<Vec<u8>> {
        let vault_id = self.vault_id()?;
        let key_epoch = self.key_epoch()?;
        let (kdf, salt) = self.kdf_and_salt()?;
        let mut env = Envelope::new(vault_id, key_epoch, kdf, &salt);
        let aad = env.aad()?;
        let payload = self.read(|u| u.key.seal(&aad, &serde_json::to_vec(data)?))?;
        env.set_payload(&payload);
        env.to_bytes()
    }

    /// `Some` when the envelope was written with this vault's current key (or one it replaced this session).
    pub fn open_envelope(&self, env: &Envelope) -> AppResult<Option<SyncData>> {
        if env.vault_id != self.vault_id()? {
            return Ok(None);
        }
        let (_, salt) = self.kdf_and_salt()?;
        let env_salt = env.salt_bytes()?;
        let aad = env.aad()?;
        let plain = self.read(|u| {
            let key = if env_salt == salt {
                Some(&u.key)
            } else {
                u.old_keys
                    .iter()
                    .find(|(s, _)| *s == env_salt)
                    .map(|(_, k)| k)
            };
            key.map(|k| k.open(&aad, &env.payload_bytes()?))
                .transpose()
        })?;
        plain
            .map(|p| serde_json::from_slice(&p).map_err(Into::into))
            .transpose()
    }

    /// Switch this vault to the key of a sync envelope (its password becomes the master password here).
    pub fn adopt_envelope_key(&self, env: &Envelope, key: MasterKey) -> AppResult<()> {
        self.rekey(
            key,
            &env.kdf,
            &env.salt_bytes()?,
            env.key_epoch,
            &env.vault_id,
        )
    }

    /// Make local state equal to `merged`. Returns true when visible data changed.
    pub fn apply_sync(&self, merged: &SyncData) -> AppResult<bool> {
        let mut normalized = merged.clone();
        normalized.normalize();
        let merged = &normalized;
        let local_tombs = self.store.all_tombstones()?;
        self.write(|u| {
            let mut puts = Vec::new();
            let mut deletes = Vec::new();

            // Only records the merge explicitly deleted go away; anything created or edited
            // locally after the snapshot was taken is kept (and pushed by the next sync).
            let merged_tomb_ids: HashSet<&str> =
                merged.tombstones.iter().map(|t| t.id.as_str()).collect();
            let mut new_projects = Vec::new();
            for p in &merged.projects {
                match u.projects.get(&p.id) {
                    Some(old) if old.updated_at > p.updated_at || same(old, p) => {}
                    _ => {
                        puts.push((
                            p.id.clone(),
                            "project".to_string(),
                            u.key.seal_json(&p.id, p)?,
                        ));
                        new_projects.push(p.clone());
                    }
                }
            }
            let gone_p: Vec<String> = u
                .projects
                .keys()
                .filter(|id| merged_tomb_ids.contains(id.as_str()))
                .cloned()
                .collect();
            deletes.extend(gone_p.iter().cloned());

            let mut new_items = Vec::new();
            for i in &merged.items {
                match u.items.get(&i.id) {
                    Some(old) if old.updated_at > i.updated_at || same(old, i) => {}
                    _ => {
                        puts.push((i.id.clone(), "item".to_string(), u.key.seal_json(&i.id, i)?));
                        new_items.push(i.clone());
                    }
                }
            }
            let gone_i: Vec<String> = u
                .items
                .values()
                .filter(|i| {
                    merged_tomb_ids.contains(i.id.as_str()) || gone_p.contains(&i.project_id)
                })
                .map(|i| i.id.clone())
                .collect();
            for id in &gone_i {
                deletes.push(id.clone());
                deletes.push(check_id(id));
            }

            let drop_tombs: Vec<String> = local_tombs
                .iter()
                .filter(|t| !merged_tomb_ids.contains(t.id.as_str()))
                .map(|t| t.id.clone())
                .collect();
            let new_tombs: Vec<Tombstone> = merged
                .tombstones
                .iter()
                .filter(|t| !local_tombs.contains(t))
                .cloned()
                .collect();

            let mut settings_changed = false;
            if merged.shared.updated_at > u.settings.shared_updated_at {
                u.settings.sections = merged.shared.sections.clone();
                u.settings.groups = merged.shared.groups.clone();
                u.settings.shared_updated_at = merged.shared.updated_at;
                settings_changed = true;
            }
            if let Some(active) = u.settings.active_project_id.clone()
                && gone_p.contains(&active)
            {
                u.settings.active_project_id = None;
                settings_changed = true;
            }
            if settings_changed {
                puts.push((
                    SETTINGS_ID.into(),
                    "settings".into(),
                    u.key.seal_json(SETTINGS_ID, &u.settings)?,
                ));
            }

            let changed = !puts.is_empty() || !deletes.is_empty();
            if changed || !drop_tombs.is_empty() || !new_tombs.is_empty() {
                self.store
                    .apply_batch(&puts, &deletes, &new_tombs, &drop_tombs)?;
            }
            for p in new_projects {
                u.projects.insert(p.id.clone(), p);
            }
            for id in gone_p {
                u.projects.remove(&id);
            }
            for i in new_items {
                u.items.insert(i.id.clone(), i);
            }
            for id in gone_i {
                u.items.remove(&id);
                u.checks.remove(&id);
            }
            Ok(changed)
        })
    }

    /// Create this vault from a sync envelope (new device). Leaves the vault unlocked.
    pub fn restore_from(&self, env: &Envelope, password: &str) -> AppResult<()> {
        if self.is_initialized()? {
            return Err(AppError::AlreadyInitialized);
        }
        let (key, mut data) = open_envelope_with_password(env, password)?;
        self.note_password(password);
        for item in &mut data.items {
            crate::kinds::lock_secret_fields(item);
        }
        let salt = env.salt_bytes()?;
        let mut settings = Settings::default();
        if data.shared.updated_at > 0 {
            settings.sections = data.shared.sections.clone();
            settings.groups = data.shared.groups.clone();
            settings.shared_updated_at = data.shared.updated_at;
        }
        let mut puts = Vec::new();
        for p in &data.projects {
            puts.push((
                p.id.clone(),
                "project".to_string(),
                key.seal_json(&p.id, p)?,
            ));
        }
        for i in &data.items {
            puts.push((i.id.clone(), "item".to_string(), key.seal_json(&i.id, i)?));
        }
        puts.push((
            SETTINGS_ID.into(),
            "settings".into(),
            key.seal_json(SETTINGS_ID, &settings)?,
        ));
        self.store.apply_batch(&puts, &[], &data.tombstones, &[])?;
        self.store.set_meta("kdf", &serde_json::to_vec(&env.kdf)?)?;
        self.store.set_meta("salt", &salt)?;
        self.store.set_meta("vault_id", env.vault_id.as_bytes())?;
        self.store
            .set_meta("key_epoch", env.key_epoch.to_string().as_bytes())?;
        // The verifier is written last: it is what marks the vault as initialized.
        self.store
            .set_meta("verifier", &key.seal(b"verifier", VERIFIER)?)?;
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        *guard = Some(Unlocked {
            key,
            old_keys: Vec::new(),
            projects: data
                .projects
                .iter()
                .map(|p| (p.id.clone(), p.clone()))
                .collect(),
            items: data
                .items
                .iter()
                .map(|i| (i.id.clone(), i.clone()))
                .collect(),
            settings,
            checks: HashMap::new(),
        });
        drop(guard);
        self.touch();
        Ok(())
    }
}

fn check_id(item_id: &str) -> String {
    format!("check:{item_id}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent;
    use crate::agent_write;
    use crate::model::{AgentPolicy, Field};

    fn temp_vault(pw: &str) -> (Vault, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("devhub-test-{}", uuid::Uuid::new_v4()));
        let vault = Vault::new(Store::open(&dir.join("vault.db")).unwrap());
        vault.init(pw).unwrap();
        (vault, dir)
    }

    #[test]
    fn weak_master_password_is_rejected() {
        let dir = std::env::temp_dir().join(format!("devhub-test-{}", uuid::Uuid::new_v4()));
        let vault = Vault::new(Store::open(&dir.join("vault.db")).unwrap());
        assert!(matches!(vault.init("password1234"), Err(AppError::Invalid(_))));
        assert!(!vault.is_initialized().unwrap());
        drop(vault);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sync_envelope_header_is_authenticated() {
        let (vault, dir) = temp_vault("violet-tractor-moss-ledger-87");
        let data = vault.export_sync().unwrap();
        let bytes = vault.seal_envelope(&data).unwrap();
        let env = Envelope::parse(&bytes).unwrap();
        assert_eq!(env.version, 2);
        assert!(vault.open_envelope(&env).unwrap().is_some());

        // Any header change must break authentication, not be trusted silently.
        let mut t = env.clone();
        t.key_epoch += 1;
        assert!(vault.open_envelope(&t).is_err());
        let mut t = env.clone();
        t.kdf.t += 1;
        assert!(vault.open_envelope(&t).is_err());
        let mut t = env.clone();
        t.version = 1; // downgrade to the legacy AAD
        assert!(vault.open_envelope(&t).is_err());

        // Files written by the previous format (AAD = vault id only) still open.
        let mut legacy = env.clone();
        legacy.version = 1;
        let aad = legacy.aad().unwrap();
        let payload = vault
            .read(|u| u.key.seal(&aad, &serde_json::to_vec(&data)?))
            .unwrap();
        legacy.set_payload(&payload);
        assert!(vault.open_envelope(&legacy).unwrap().is_some());

        vault.lock();
        drop(vault);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn env_names() {
        assert!(is_env_name("CLOUDFLARE_API_TOKEN"));
        assert!(!is_env_name("1ABC"));
        assert!(!is_env_name("api token"));
    }

    fn test_project(id: &str) -> Project {
        Project {
            id: id.into(),
            name: "Test project".into(),
            group: String::new(),
            color: String::new(),
            description: String::new(),
            repo_path: String::new(),
            agent_policy: AgentPolicy::Ask,
            agent_notes: String::new(),
            pinned: false,
            archived: false,
            created_at: 1,
            updated_at: 1,
        }
    }

    fn test_field(key: &str, value: &str, secret: bool, ftype: &str) -> Field {
        Field {
            key: key.into(),
            label: String::new(),
            value: value.into(),
            secret,
            ftype: ftype.into(),
            has_value: false,
        }
    }

    fn test_item(id: &str, project_id: &str, fields: Vec<Field>) -> Item {
        Item {
            id: id.into(),
            project_id: project_id.into(),
            linked_project_ids: Vec::new(),
            kind: "env".into(),
            title: "Environment".into(),
            section: "DevOps".into(),
            tags: Vec::new(),
            fields,
            notes: String::new(),
            agent_hidden: false,
            favorite: false,
            created_at: 10,
            updated_at: 1234,
        }
    }

    #[test]
    fn save_item_locks_secret_names_and_preserves_user_secret_flags() {
        let (vault, dir) = temp_vault("violet-tractor-moss-ledger-87");
        let project = vault
            .save_project(test_project("project-save-secret"))
            .unwrap();
        let item = test_item(
            "",
            &project.id,
            vec![
                test_field(
                    "CF_INFRA_API_TOKEN",
                    "cf-test-token-value-123",
                    false,
                    "text",
                ),
                test_field("NODE_ENV", "production", true, "text"),
            ],
        );

        let saved = vault.save_item(item).unwrap();
        assert!(saved.fields[0].secret);
        assert_eq!(saved.fields[0].ftype, "password");
        assert!(saved.fields[0].value.is_empty());
        assert!(saved.fields[1].secret);

        vault
            .read(|u| {
                let memory = u.item(&saved.id)?;
                assert!(memory.fields[0].secret);
                assert_eq!(memory.fields[0].value, "cf-test-token-value-123");
                assert!(memory.fields[1].secret);
                let blob = vault
                    .store
                    .get_record(&saved.id)?
                    .ok_or_else(|| other("saved item record missing"))?;
                let stored: Item = u.key.open_json(&saved.id, &blob)?;
                assert!(stored.fields[0].secret);
                assert_eq!(stored.fields[0].ftype, "password");
                assert!(stored.fields[1].secret);
                Ok(())
            })
            .unwrap();
        drop(vault);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unlock_migrates_secret_fields_without_changing_item_timestamps() {
        let (vault, dir) = temp_vault("violet-tractor-moss-ledger-87");
        let unsafe_item = test_item(
            "legacy-secret",
            "legacy-project",
            vec![test_field(
                "CF_INFRA_API_TOKEN",
                "legacy-token",
                false,
                "text",
            )],
        );
        let clean_item = test_item(
            "legacy-clean",
            "legacy-project",
            vec![test_field("NODE_ENV", "production", false, "text")],
        );
        vault
            .read(|u| {
                vault.store.put_record(
                    &unsafe_item.id,
                    "item",
                    &u.key.seal_json(&unsafe_item.id, &unsafe_item)?,
                )?;
                vault.store.put_record(
                    &clean_item.id,
                    "item",
                    &u.key.seal_json(&clean_item.id, &clean_item)?,
                )?;
                Ok(())
            })
            .unwrap();
        let clean_before = vault.store.get_record(&clean_item.id).unwrap().unwrap();
        vault.clear_dirty(i64::MAX);
        vault.lock();

        vault.unlock("violet-tractor-moss-ledger-87").unwrap();
        assert!(vault.pending_change_at() > 0);
        vault
            .read(|u| {
                let memory = u.item(&unsafe_item.id)?;
                assert!(memory.fields[0].secret);
                assert_eq!(memory.fields[0].ftype, "password");
                assert_eq!(memory.updated_at, unsafe_item.updated_at);
                let unsafe_blob = vault
                    .store
                    .get_record(&unsafe_item.id)?
                    .ok_or_else(|| other("migrated item record missing"))?;
                let stored: Item = u.key.open_json(&unsafe_item.id, &unsafe_blob)?;
                assert!(stored.fields[0].secret);
                assert_eq!(stored.updated_at, unsafe_item.updated_at);
                assert_eq!(
                    vault.store.get_record(&clean_item.id)?.as_deref(),
                    Some(clean_before.as_slice())
                );
                Ok(())
            })
            .unwrap();
        drop(vault);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn apply_sync_locks_secret_fields_before_storing_them() {
        let (vault, dir) = temp_vault("violet-tractor-moss-ledger-87");
        let project = vault
            .save_project(test_project("project-sync-secret"))
            .unwrap();
        let incoming = test_item(
            "sync-secret",
            &project.id,
            vec![test_field(
                "CF_INFRA_API_TOKEN",
                "incoming-token",
                false,
                "text",
            )],
        );
        let merged = SyncData {
            items: vec![incoming],
            ..SyncData::default()
        };

        assert!(vault.apply_sync(&merged).unwrap());
        vault
            .read(|u| {
                let memory = u.item("sync-secret")?;
                assert!(memory.fields[0].secret);
                assert_eq!(memory.fields[0].ftype, "password");
                let blob = vault
                    .store
                    .get_record("sync-secret")?
                    .ok_or_else(|| other("synced item record missing"))?;
                let stored: Item = u.key.open_json("sync-secret", &blob)?;
                assert!(stored.fields[0].secret);
                Ok(())
            })
            .unwrap();
        drop(vault);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn agent_context_and_write_summary_withhold_unlocked_secret_names() {
        let (vault, dir) = temp_vault("violet-tractor-moss-ledger-87");
        let project = vault
            .save_project(test_project("project-agent-secret"))
            .unwrap();
        let item = test_item(
            "agent-secret",
            &project.id,
            vec![
                test_field(
                    "CF_INFRA_API_TOKEN",
                    "cf-test-token-value-123",
                    false,
                    "text",
                ),
                test_field("NODE_ENV", "production", false, "text"),
            ],
        );
        let masked = item.masked();
        assert!(masked.fields[0].secret);
        assert!(masked.fields[0].value.is_empty());
        assert_eq!(item.fields[0].value, "cf-test-token-value-123");
        vault
            .write(|u| {
                u.items.insert(item.id.clone(), item.clone());
                let context = agent::context_markdown(u, u.project(&project.id)?);
                assert!(!context.contains("cf-test-token-value-123"));
                let secrets_line = context
                    .lines()
                    .find(|line| line.starts_with("  - secrets stored"))
                    .ok_or_else(|| other("secrets stored line missing from context"))?;
                assert!(secrets_line.contains("CF_INFRA_API_TOKEN"));
                assert!(
                    !context
                        .lines()
                        .any(|line| line.contains("CF_INFRA_API_TOKEN:"))
                );
                assert!(context.contains("NODE_ENV: production"));
                let summary = agent_write::item_summary(u, &item);
                let field = summary["fields"]
                    .as_array()
                    .and_then(|fields| fields.first())
                    .ok_or_else(|| other("summary field missing"))?;
                assert!(field["value"].is_null());
                assert!(field["secret"].as_bool().unwrap_or(false));
                Ok(())
            })
            .unwrap();
        drop(vault);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn restore_from_locks_unsecured_secret_names_in_memory_and_storage() {
        let password = "violet-tractor-moss-ledger-87";
        let (source, source_dir) = temp_vault(password);
        let target_dir = std::env::temp_dir().join(format!("devhub-test-{}", uuid::Uuid::new_v4()));
        let restored = Vault::new(Store::open(&target_dir.join("vault.db")).unwrap());
        let project = test_project("restore-project");
        let incoming = test_item(
            "restore-secret",
            &project.id,
            vec![test_field(
                "CF_INFRA_API_TOKEN",
                "restored-token",
                false,
                "text",
            )],
        );
        let data = SyncData {
            projects: vec![project],
            items: vec![incoming],
            ..SyncData::default()
        };
        let bytes = source.seal_envelope(&data).unwrap();
        let envelope = Envelope::parse(&bytes).unwrap();

        restored.restore_from(&envelope, password).unwrap();
        restored
            .read(|u| {
                let memory = u.item("restore-secret")?;
                assert!(memory.fields[0].secret);
                let blob = restored
                    .store
                    .get_record("restore-secret")?
                    .ok_or_else(|| other("restored item record missing"))?;
                let stored: Item = u.key.open_json("restore-secret", &blob)?;
                assert!(stored.fields[0].secret);
                Ok(())
            })
            .unwrap();

        drop(restored);
        drop(source);
        let _ = std::fs::remove_dir_all(target_dir);
        let _ = std::fs::remove_dir_all(source_dir);
    }
}
