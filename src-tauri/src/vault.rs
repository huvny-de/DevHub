//! The unlocked, in-memory view of the encrypted store.

use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use std::time::Instant;

use zeroize::Zeroize;

use crate::crypto::{self, KdfParams, MasterKey};
use crate::error::{AppError, AppResult, other};
use crate::model::{AuditEntry, CheckResult, Item, Project, Settings, Snapshot, now_ms};
use crate::store::Store;

const VERIFIER: &[u8] = b"devhub-verifier-v1";
const SETTINGS_ID: &str = "settings";

pub struct Unlocked {
    key: MasterKey,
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
        self.projects.get(id).ok_or_else(|| AppError::NotFound(format!("project {id}")))
    }

    pub fn item(&self, id: &str) -> AppResult<&Item> {
        self.items.get(id).ok_or_else(|| AppError::NotFound(format!("item {id}")))
    }

    pub fn project_items(&self, project_id: &str) -> Vec<&Item> {
        let mut v: Vec<&Item> = self.items.values().filter(|i| i.belongs_to(project_id)).collect();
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
        env.push(("DEVHUB_PROJECT".into(), self.projects.get(project_id).map(|p| p.name.clone()).unwrap_or_default()));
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
}

impl Vault {
    pub fn new(store: Store) -> Self {
        Self { store, inner: RwLock::new(None), last_activity: Mutex::new(Instant::now()) }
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
        self.last_activity.lock().map(|t| t.elapsed().as_secs()).unwrap_or(0)
    }

    pub fn init(&self, password: &str) -> AppResult<()> {
        if self.is_initialized()? {
            return Err(AppError::AlreadyInitialized);
        }
        validate_password(password)?;
        let params = KdfParams::default();
        let salt = crypto::random_bytes::<16>()?;
        let key = crypto::derive_key(password, &salt, &params)?;
        let verifier = key.seal(b"verifier", VERIFIER)?;
        let settings = Settings::default();
        self.store.set_meta("kdf", &serde_json::to_vec(&params)?)?;
        self.store.set_meta("salt", &salt)?;
        self.store.put_record(SETTINGS_ID, "settings", &key.seal_json(SETTINGS_ID, &settings)?)?;
        self.store.set_meta("verifier", &verifier)?;
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        *guard = Some(Unlocked {
            key,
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
        let verifier = self.store.get_meta("verifier")?.ok_or(AppError::NotInitialized)?;
        let salt = self.store.get_meta("salt")?.ok_or(AppError::NotInitialized)?;
        let params: KdfParams =
            serde_json::from_slice(&self.store.get_meta("kdf")?.ok_or(AppError::NotInitialized)?)?;
        let key = crypto::derive_key(password, &salt, &params)?;
        match key.open(b"verifier", &verifier) {
            Ok(v) if v.as_slice() == VERIFIER => Ok(key),
            _ => Err(AppError::WrongPassword),
        }
    }

    pub fn unlock(&self, password: &str) -> AppResult<()> {
        let key = self.derive_existing(password)?;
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
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        *guard = Some(Unlocked { key, projects, items, settings, checks });
        drop(guard);
        self.touch();
        Ok(())
    }

    pub fn lock(&self) {
        if let Ok(mut g) = self.inner.write() {
            *g = None;
        }
    }

    pub fn change_password(&self, old: &str, new: &str) -> AppResult<()> {
        validate_password(new)?;
        self.derive_existing(old)?;
        let params = KdfParams::default();
        let salt = crypto::random_bytes::<16>()?;
        let new_key = crypto::derive_key(new, &salt, &params)?;
        let mut guard = self.inner.write().map_err(|_| other("lock poisoned"))?;
        let u = guard.as_mut().ok_or(AppError::Locked)?;
        let mut records = Vec::new();
        for p in u.projects.values() {
            records.push((p.id.clone(), "project".to_string(), new_key.seal_json(&p.id, p)?));
        }
        for i in u.items.values() {
            records.push((i.id.clone(), "item".to_string(), new_key.seal_json(&i.id, i)?));
        }
        for c in u.checks.values() {
            let id = check_id(&c.item_id);
            records.push((id.clone(), "check".to_string(), new_key.seal_json(&id, c)?));
        }
        records.push((SETTINGS_ID.into(), "settings".into(), new_key.seal_json(SETTINGS_ID, &u.settings)?));
        let meta = vec![
            ("kdf", serde_json::to_vec(&params)?),
            ("salt", salt.to_vec()),
            ("verifier", new_key.seal(b"verifier", VERIFIER)?),
        ];
        self.store.rewrite_all(&meta, &records)?;
        u.key = new_key;
        Ok(())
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
            projects.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            let items = u.items.values().map(Item::masked).collect();
            Ok(Snapshot { projects, items, settings: u.settings.clone(), checks: u.checks.values().cloned().collect() })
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
            self.store.put_record(&p.id, "project", &u.key.seal_json(&p.id, &p)?)?;
            u.projects.insert(p.id.clone(), p.clone());
            Ok(p)
        })
    }

    pub fn delete_project(&self, id: &str) -> AppResult<()> {
        self.write(|u| {
            let mut ids = vec![id.to_string()];
            let owned: Vec<String> = u.items.values().filter(|i| i.project_id == id).map(|i| i.id.clone()).collect();
            for iid in &owned {
                ids.push(iid.clone());
                ids.push(check_id(iid));
            }
            // Unlink from items owned by other projects.
            let mut relinked = Vec::new();
            for item in u.items.values_mut() {
                if item.linked_project_ids.iter().any(|p| p == id) {
                    item.linked_project_ids.retain(|p| p != id);
                    relinked.push(item.clone());
                }
            }
            for item in &relinked {
                self.store.put_record(&item.id, "item", &u.key.seal_json(&item.id, item)?)?;
            }
            self.store.delete_records(&ids)?;
            u.projects.remove(id);
            for iid in owned {
                u.items.remove(&iid);
                u.checks.remove(&iid);
            }
            if u.settings.active_project_id.as_deref() == Some(id) {
                u.settings.active_project_id = None;
                self.store.put_record(SETTINGS_ID, "settings", &u.key.seal_json(SETTINGS_ID, &u.settings)?)?;
            }
            Ok(())
        })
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
            item.linked_project_ids.retain(|p| p != &item.project_id && u.projects.contains_key(p));
            for f in &mut item.fields {
                f.has_value = false;
                f.key = f.key.trim().to_string();
            }
            item.fields.retain(|f| !f.key.is_empty());
            self.store.put_record(&item.id, "item", &u.key.seal_json(&item.id, &item)?)?;
            u.items.insert(item.id.clone(), item.clone());
            Ok(item.masked())
        })
    }

    pub fn delete_item(&self, id: &str) -> AppResult<()> {
        self.write(|u| {
            self.store.delete_records(&[id.to_string(), check_id(id)])?;
            u.items.remove(id);
            u.checks.remove(id);
            Ok(())
        })
    }

    pub fn update_settings(&self, f: impl FnOnce(&mut Settings)) -> AppResult<Settings> {
        self.write(|u| {
            f(&mut u.settings);
            self.store.put_record(SETTINGS_ID, "settings", &u.key.seal_json(SETTINGS_ID, &u.settings)?)?;
            Ok(u.settings.clone())
        })
    }

    pub fn save_check(&self, c: CheckResult) -> AppResult<()> {
        self.write(|u| {
            let id = check_id(&c.item_id);
            self.store.put_record(&id, "check", &u.key.seal_json(&id, &c)?)?;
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
            Ok(rows.into_iter().filter_map(|(_, blob)| u.key.open_json("audit", &blob).ok()).collect())
        })
    }
}

fn check_id(item_id: &str) -> String {
    format!("check:{item_id}")
}

fn validate_password(pw: &str) -> AppResult<()> {
    if pw.chars().count() < 8 {
        return Err(AppError::Invalid("master password tối thiểu 8 ký tự".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_names() {
        assert!(is_env_name("CLOUDFLARE_API_TOKEN"));
        assert!(!is_env_name("1ABC"));
        assert!(!is_env_name("api token"));
    }
}
