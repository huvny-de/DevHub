use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

use crate::agent::{self, ApprovalRequest};
use crate::cloudflare::Cf;
use crate::error::{AppError, AppResult, other};
use crate::model::{
    AuditEntry, CheckResult, Item, Project, Settings, Snapshot, VaultStatus, now_ms,
};
use crate::runner::{self, Program, RunInfo, RunSpec};
use crate::sync::{self, Provider, RemoteProbe, SyncReport, SyncStatus};
use crate::totp::{self, TotpCode};
use crate::{AppState, clipboard, kinds, monitor, sshconfig};

fn audit(st: &AppState, action: &str, project: &str, detail: &str) {
    st.vault.audit(AuditEntry {
        ts: now_ms(),
        source: "app".into(),
        action: action.into(),
        project: project.into(),
        detail: detail.into(),
        outcome: "ok".into(),
    });
}

fn project_name(st: &AppState, id: &str) -> String {
    st.vault
        .read(|u| Ok(u.project(id)?.name.clone()))
        .unwrap_or_default()
}

// ---------- vault ----------

#[tauri::command]
pub fn vault_status(st: State<'_, AppState>) -> AppResult<VaultStatus> {
    Ok(VaultStatus {
        initialized: st.vault.is_initialized()?,
        unlocked: st.vault.is_unlocked(),
        data_dir: st.data_dir.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
pub async fn vault_init(
    app: AppHandle,
    st: State<'_, AppState>,
    password: String,
) -> AppResult<()> {
    let vault = st.vault.clone();
    tauri::async_runtime::spawn_blocking(move || vault.init(&password))
        .await
        .map_err(|e| other(e.to_string()))??;
    crate::on_unlocked(&app).await;
    Ok(())
}

#[tauri::command]
pub async fn vault_unlock(
    app: AppHandle,
    st: State<'_, AppState>,
    password: String,
) -> AppResult<()> {
    let vault = st.vault.clone();
    tauri::async_runtime::spawn_blocking(move || vault.unlock(&password))
        .await
        .map_err(|e| other(e.to_string()))??;
    crate::on_unlocked(&app).await;
    Ok(())
}

#[tauri::command]
pub fn vault_lock(app: AppHandle) -> AppResult<()> {
    crate::lock_now(&app);
    Ok(())
}

#[tauri::command]
pub async fn vault_change_password(
    st: State<'_, AppState>,
    old: String,
    new: String,
) -> AppResult<()> {
    let vault = st.vault.clone();
    tauri::async_runtime::spawn_blocking(move || vault.change_password(&old, &new))
        .await
        .map_err(|e| other(e.to_string()))?
}

/// Strength of a candidate master password (live meter in the UI; no vault access).
#[tauri::command]
pub fn password_check(password: String) -> crate::password::PasswordCheck {
    crate::password::check(&password)
}

#[tauri::command]
pub fn touch(st: State<'_, AppState>) {
    st.vault.touch();
}

#[tauri::command]
pub fn get_snapshot(st: State<'_, AppState>) -> AppResult<Snapshot> {
    st.vault.snapshot()
}

#[tauri::command]
pub fn export_backup(st: State<'_, AppState>, path: String) -> AppResult<()> {
    if !st.vault.is_unlocked() {
        return Err(AppError::Locked);
    }
    st.vault.store().backup_to(&PathBuf::from(&path))?;
    audit(&st, "backup", "", &path);
    Ok(())
}

// ---------- projects & items ----------

#[tauri::command]
pub fn save_project(st: State<'_, AppState>, project: Project) -> AppResult<Project> {
    st.vault.save_project(project)
}

#[tauri::command]
pub fn delete_project(st: State<'_, AppState>, id: String) -> AppResult<()> {
    let name = project_name(&st, &id);
    st.vault.delete_project(&id)?;
    audit(&st, "delete_project", &name, "");
    Ok(())
}

#[tauri::command]
pub fn save_item(st: State<'_, AppState>, item: Item) -> AppResult<Item> {
    st.vault.save_item(item)
}

#[tauri::command]
pub fn delete_item(st: State<'_, AppState>, id: String) -> AppResult<()> {
    st.vault.delete_item(&id)
}

/// Full item including secrets, for the edit form.
#[tauri::command]
pub fn get_item(st: State<'_, AppState>, id: String) -> AppResult<Item> {
    st.vault.read(|u| Ok(u.item(&id)?.clone()))
}

fn field_value(st: &AppState, item_id: &str, key: &str) -> AppResult<(String, String, String)> {
    st.vault.read(|u| {
        let item = u.item(item_id)?;
        let f = item
            .fields
            .iter()
            .find(|f| f.key == key)
            .ok_or_else(|| AppError::NotFound(format!("field {key}")))?;
        let pname = u
            .projects
            .get(&item.project_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        Ok((f.value.clone(), item.title.clone(), pname))
    })
}

#[tauri::command]
pub fn reveal_field(st: State<'_, AppState>, item_id: String, key: String) -> AppResult<String> {
    let (v, title, pname) = field_value(&st, &item_id, &key)?;
    audit(&st, "reveal", &pname, &format!("{title}.{key}"));
    Ok(v)
}

#[tauri::command]
pub fn copy_field(st: State<'_, AppState>, item_id: String, key: String) -> AppResult<()> {
    let (v, title, pname) = field_value(&st, &item_id, &key)?;
    let secs = st
        .vault
        .read(|u| Ok(u.settings.clipboard_clear_seconds))
        .unwrap_or(30);
    clipboard::copy(&v, secs)?;
    audit(&st, "copy", &pname, &format!("{title}.{key}"));
    Ok(())
}

#[tauri::command]
pub fn copy_text(st: State<'_, AppState>, text: String) -> AppResult<()> {
    let secs = st
        .vault
        .read(|u| Ok(u.settings.clipboard_clear_seconds))
        .unwrap_or(30);
    clipboard::copy(&text, secs)
}

#[tauri::command]
pub fn totp_code(st: State<'_, AppState>, item_id: String, key: String) -> AppResult<TotpCode> {
    let (v, _, _) = field_value(&st, &item_id, &key)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| other(e.to_string()))?
        .as_secs();
    totp::generate(&v, secs)
}

// ---------- settings ----------

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    st: State<'_, AppState>,
    settings: Settings,
) -> AppResult<Settings> {
    let before = st.vault.read(|u| Ok(u.settings.clone()))?;
    let saved = st.vault.update_settings(|s| {
        let active = s.active_project_id.clone();
        let last_check = s.last_check_at;
        *s = settings;
        s.active_project_id = active;
        s.last_check_at = last_check;
        s.auto_lock_minutes = s.auto_lock_minutes.min(24 * 60);
        s.clipboard_clear_seconds = s.clipboard_clear_seconds.clamp(5, 600);
    })?;
    if before.global_shortcut != saved.global_shortcut {
        crate::register_shortcut(&app, &saved.global_shortcut)?;
    }
    if before.bridge_enabled != saved.bridge_enabled || before.bridge_port != saved.bridge_port {
        crate::apply_bridge(&app).await;
    }
    if before.screen_guard != saved.screen_guard {
        crate::screen_guard::apply(&app);
        audit(
            &st,
            "screen_guard",
            "",
            if saved.screen_guard {
                "bật ẩn nội dung khi chụp / quay màn hình"
            } else {
                "tắt ẩn nội dung khi chụp / quay màn hình"
            },
        );
    }
    Ok(saved)
}

#[tauri::command]
pub fn screen_guard_status(st: State<'_, AppState>) -> crate::screen_guard::GuardStatus {
    st.screen_guard.status()
}

#[tauri::command]
pub fn set_active_project(
    app: AppHandle,
    st: State<'_, AppState>,
    id: Option<String>,
) -> AppResult<Settings> {
    let s = st
        .vault
        .update_settings(|s| s.active_project_id = id.clone())?;
    let _ = app.emit("active-project-changed", &id);
    Ok(s)
}

// ---------- launching ----------

#[tauri::command]
pub fn open_url(url: String) -> AppResult<()> {
    let lower = url.to_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(AppError::Invalid("chỉ mở được URL http(s)".into()));
    }
    tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| other(e.to_string()))
}

#[tauri::command]
pub fn open_path(path: String) -> AppResult<()> {
    if !std::path::Path::new(&path).exists() {
        return Err(AppError::NotFound(path));
    }
    tauri_plugin_opener::open_path(path, None::<&str>).map_err(|e| other(e.to_string()))
}

#[tauri::command]
pub fn open_in_editor(path: String) -> AppResult<()> {
    if !std::path::Path::new(&path).exists() {
        return Err(AppError::NotFound(path));
    }
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "code", &path]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
        .map_err(|e| other(format!("không mở được VS Code: {e}")))?;
    Ok(())
}

#[tauri::command]
pub fn open_project_terminal(st: State<'_, AppState>, project_id: String) -> AppResult<()> {
    let (p, env) = st
        .vault
        .read(|u| Ok((u.project(&project_id)?.clone(), u.project_env(&project_id))))?;
    let names: Vec<String> = env.iter().map(|(k, _)| k.clone()).collect();
    let script = format!(
        "Write-Host 'DevHub · {}' -ForegroundColor Cyan; Write-Host 'Env: {}' -ForegroundColor DarkGray",
        p.name.replace('\'', "''"),
        names.join(", ")
    );
    let cwd = (!p.repo_path.is_empty()).then(|| PathBuf::from(&p.repo_path));
    runner::open_terminal(&p.name, cwd.as_deref(), &env, &script)?;
    audit(&st, "terminal", &p.name, "");
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConnectResult {
    pub password_copied: bool,
}

#[tauri::command]
pub fn ssh_connect(st: State<'_, AppState>, item_id: String) -> AppResult<SshConnectResult> {
    let (item, pname) = st.vault.read(|u| {
        let i = u.item(&item_id)?.clone();
        let n = u
            .projects
            .get(&i.project_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        Ok((i, n))
    })?;
    let target = runner::ssh_target(&item, &st.runtime_dir)?;
    let mut password_copied = false;
    if !target.has_key
        && let Some(pw) = target.password.as_deref()
    {
        let secs = st
            .vault
            .read(|u| Ok(u.settings.clipboard_clear_seconds))
            .unwrap_or(30);
        clipboard::copy(pw, secs.max(45))?;
        password_copied = true;
    }
    runner::open_terminal(
        &item.title,
        None,
        &[],
        &runner::ssh_interactive_script(&target),
    )?;
    audit(&st, "ssh_connect", &pname, &item.title);
    Ok(SshConnectResult { password_copied })
}

#[tauri::command]
pub fn ssh_command_line(st: State<'_, AppState>, item_id: String) -> AppResult<String> {
    let item = st.vault.read(|u| Ok(u.item(&item_id)?.clone()))?;
    let t = runner::ssh_target(&item, &st.runtime_dir)?;
    let mut parts = vec!["ssh".to_string()];
    for a in t.args.iter().chain(std::iter::once(&t.user_host)) {
        if a.contains(' ') {
            parts.push(format!("\"{a}\""))
        } else {
            parts.push(a.clone())
        }
    }
    Ok(parts.join(" "))
}

/// Start a captured run of a PowerShell script in the project's repo with its env.
#[tauri::command]
pub fn start_run(
    app: AppHandle,
    st: State<'_, AppState>,
    project_id: String,
    script: String,
    cwd: Option<String>,
) -> AppResult<String> {
    let (p, env) = st
        .vault
        .read(|u| Ok((u.project(&project_id)?.clone(), u.project_env(&project_id))))?;
    let dir = cwd
        .filter(|c| !c.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| (!p.repo_path.is_empty()).then(|| PathBuf::from(&p.repo_path)));
    let spec = RunSpec {
        title: script
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(80)
            .collect(),
        project_id: p.id.clone(),
        source: "app".into(),
        cwd: dir,
        env,
        program: Program::PowerShell(script.clone()),
        display: script.clone(),
        redact: vec![],
    };
    let (id, _) = st.runs.start(&app, spec, None)?;
    audit(&st, "run", &p.name, &script);
    Ok(id)
}

#[tauri::command]
pub fn start_ssh_exec(
    app: AppHandle,
    st: State<'_, AppState>,
    item_id: String,
    command: String,
) -> AppResult<String> {
    let (item, pname) = st.vault.read(|u| {
        let i = u.item(&item_id)?.clone();
        let n = u
            .projects
            .get(&i.project_id)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        Ok((i, n))
    })?;
    let (t, key_guard) = runner::ssh_target_one_shot(&item, &st.runtime_dir)?;
    let spec = RunSpec {
        title: format!(
            "ssh {}: {}",
            item.title,
            command.chars().take(60).collect::<String>()
        ),
        project_id: item.project_id.clone(),
        source: "app".into(),
        cwd: None,
        env: vec![],
        program: runner::ssh_exec_program(&t, &command),
        display: format!("ssh {} {}", t.user_host, command),
        redact: vec![],
    };
    let (id, _) = st.runs.start_with_key_guard(
        &app,
        spec,
        Some(std::time::Duration::from_secs(1800)),
        key_guard,
    )?;
    audit(
        &st,
        "ssh_exec",
        &pname,
        &format!("{} → {}", item.title, command),
    );
    Ok(id)
}

/// Run a `command` item: captured (returns run id) or in a new terminal (returns None).
#[tauri::command]
pub fn run_command_item(
    app: AppHandle,
    st: State<'_, AppState>,
    item_id: String,
    in_terminal: bool,
) -> AppResult<Option<String>> {
    let (item, p, env) = st.vault.read(|u| {
        let i = u.item(&item_id)?.clone();
        let p = u.project(&i.project_id)?.clone();
        let env = u.project_env(&p.id);
        Ok((i, p, env))
    })?;
    let script = item
        .field("command")
        .ok_or_else(|| AppError::Invalid("item thiếu command".into()))?
        .to_string();
    let cwd = item
        .field("cwd")
        .map(|c| {
            let path = PathBuf::from(c);
            if path.is_absolute() {
                path
            } else {
                PathBuf::from(&p.repo_path).join(path)
            }
        })
        .or_else(|| (!p.repo_path.is_empty()).then(|| PathBuf::from(&p.repo_path)));
    audit(&st, "run_command", &p.name, &item.title);
    if in_terminal {
        runner::open_terminal(&item.title, cwd.as_deref(), &env, &script)?;
        return Ok(None);
    }
    let spec = RunSpec {
        title: item.title.clone(),
        project_id: p.id.clone(),
        source: "app".into(),
        cwd,
        env,
        program: Program::PowerShell(script.clone()),
        display: script,
        redact: vec![],
    };
    let (id, _) = st.runs.start(&app, spec, None)?;
    Ok(Some(id))
}

#[tauri::command]
pub fn list_runs(st: State<'_, AppState>) -> Vec<RunInfo> {
    st.runs.list()
}

#[tauri::command]
pub fn kill_run(st: State<'_, AppState>, run_id: String) -> AppResult<()> {
    st.runs.kill(&run_id)
}

#[tauri::command]
pub fn clear_runs(st: State<'_, AppState>) {
    st.runs.clear_finished();
}

// ---------- cloudflare ----------

fn cf(st: &AppState, item_id: &str) -> AppResult<Cf> {
    let item = st.vault.read(|u| Ok(u.item(item_id)?.clone()))?;
    if item.kind != "cloudflare" {
        return Err(AppError::Invalid("item không phải Cloudflare".into()));
    }
    Cf::from_item(&item)
}

#[tauri::command]
pub async fn cf_verify(st: State<'_, AppState>, item_id: String) -> AppResult<Value> {
    cf(&st, &item_id)?.verify().await
}

#[tauri::command]
pub async fn cf_accounts(st: State<'_, AppState>, item_id: String) -> AppResult<Vec<Value>> {
    cf(&st, &item_id)?.accounts().await
}

#[tauri::command]
pub async fn cf_zones(st: State<'_, AppState>, item_id: String) -> AppResult<Vec<Value>> {
    cf(&st, &item_id)?.zones().await
}

#[tauri::command]
pub async fn cf_dns(
    st: State<'_, AppState>,
    item_id: String,
    zone_id: String,
) -> AppResult<Vec<Value>> {
    cf(&st, &item_id)?.dns_records(&zone_id).await
}

#[tauri::command]
pub async fn cf_save_dns(
    st: State<'_, AppState>,
    item_id: String,
    zone_id: String,
    record: Value,
) -> AppResult<Value> {
    let c = cf(&st, &item_id)?;
    let r = c.save_dns(&zone_id, &record).await?;
    audit(
        &st,
        "cf_save_dns",
        "",
        &format!(
            "{} {} → {}",
            record["type"], record["name"], record["content"]
        ),
    );
    Ok(r)
}

#[tauri::command]
pub async fn cf_delete_dns(
    st: State<'_, AppState>,
    item_id: String,
    zone_id: String,
    record_id: String,
) -> AppResult<()> {
    cf(&st, &item_id)?.delete_dns(&zone_id, &record_id).await?;
    audit(&st, "cf_delete_dns", "", &record_id);
    Ok(())
}

#[tauri::command]
pub async fn cf_purge(st: State<'_, AppState>, item_id: String, zone_id: String) -> AppResult<()> {
    cf(&st, &item_id)?.purge_all(&zone_id).await?;
    audit(&st, "cf_purge", "", &zone_id);
    Ok(())
}

#[tauri::command]
pub async fn cf_workers(st: State<'_, AppState>, item_id: String) -> AppResult<Vec<Value>> {
    cf(&st, &item_id)?.workers().await
}

#[tauri::command]
pub async fn cf_pages(st: State<'_, AppState>, item_id: String) -> AppResult<Vec<Value>> {
    cf(&st, &item_id)?.pages().await
}

// ---------- monitoring ----------

#[tauri::command]
pub async fn check_item(st: State<'_, AppState>, item_id: String) -> AppResult<CheckResult> {
    let item = st.vault.read(|u| Ok(u.item(&item_id)?.clone()))?;
    let r = monitor::check_item(&item).await;
    st.vault.save_check(r.clone())?;
    Ok(r)
}

#[tauri::command]
pub async fn check_all(app: AppHandle) -> AppResult<usize> {
    crate::run_all_checks(&app).await
}

// ---------- agent ----------

#[tauri::command]
pub fn agent_context(st: State<'_, AppState>, project_id: String) -> AppResult<String> {
    st.vault
        .read(|u| Ok(agent::context_markdown(u, u.project(&project_id)?)))
}

#[tauri::command]
pub fn list_approvals(st: State<'_, AppState>) -> Vec<ApprovalRequest> {
    st.approvals.list()
}

#[tauri::command]
pub fn resolve_approval(
    st: State<'_, AppState>,
    id: String,
    approved: bool,
    grant_minutes: u32,
) -> AppResult<()> {
    st.approvals.resolve(&id, approved, grant_minutes)
}

#[tauri::command]
pub fn revoke_grants(st: State<'_, AppState>) {
    st.approvals.revoke_grants();
}

#[tauri::command]
pub fn list_audit(st: State<'_, AppState>, limit: u32) -> AppResult<Vec<AuditEntry>> {
    st.vault.recent_audit(limit.min(2000))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeInfo {
    pub running: bool,
    pub port: Option<u16>,
    pub bridge_file: String,
    pub mcp_script: String,
    pub grants: Vec<(String, u64)>,
}

#[tauri::command]
pub fn bridge_info(st: State<'_, AppState>) -> BridgeInfo {
    let port = st.bridge.port();
    BridgeInfo {
        running: port.is_some(),
        port,
        bridge_file: crate::bridge::bridge_file(&st.data_dir)
            .to_string_lossy()
            .into_owned(),
        mcp_script: st.mcp_script.to_string_lossy().into_owned(),
        grants: st.approvals.grants(),
    }
}

#[tauri::command]
pub async fn restart_bridge(app: AppHandle) -> AppResult<()> {
    crate::apply_bridge(&app).await;
    Ok(())
}

// ---------- sync ----------

#[tauri::command]
pub fn sync_status(st: State<'_, AppState>) -> SyncStatus {
    st.sync.status(&st.vault)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfigInput {
    provider: Provider,
    #[serde(default)]
    folder: String,
    #[serde(default = "yes")]
    auto: bool,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    client_secret: Option<String>,
}

fn yes() -> bool {
    true
}

#[tauri::command]
pub fn sync_configure(
    app: AppHandle,
    st: State<'_, AppState>,
    config: SyncConfigInput,
) -> AppResult<SyncStatus> {
    let mut cfg = sync::load_config(&st.vault);
    if config.provider == Provider::Folder {
        let f = config.folder.trim();
        if f.is_empty() || !std::path::Path::new(f).is_absolute() {
            return Err(AppError::Invalid(
                "hãy chọn một thư mục (đường dẫn tuyệt đối)".into(),
            ));
        }
        cfg.folder = f.to_string();
    }
    if let Some(id) = config.client_id {
        if id.trim() != cfg.client_id {
            st.sync.reset_token();
        }
        cfg.client_id = id.trim().to_string();
    }
    if let Some(secret) = config.client_secret.filter(|s| !s.trim().is_empty()) {
        cfg.client_secret = secret.trim().to_string();
    }
    cfg.provider = config.provider;
    cfg.auto = config.auto;
    sync::save_config(&st.vault, &cfg)?;
    let _ = app.emit("sync-status", ());
    Ok(st.sync.status(&st.vault))
}

#[tauri::command]
pub fn sync_detect_folders() -> Vec<String> {
    sync::detect_folders()
}

#[tauri::command]
pub async fn gdrive_connect(
    app: AppHandle,
    st: State<'_, AppState>,
    client_id: String,
    client_secret: String,
) -> AppResult<SyncStatus> {
    let secret = if client_secret.trim().is_empty() {
        sync::load_config(&st.vault).client_secret
    } else {
        client_secret
    };
    st.sync
        .connect_gdrive(&app, &st.vault, client_id, secret)
        .await?;
    let _ = app.emit("sync-status", ());
    Ok(st.sync.status(&st.vault))
}

#[tauri::command]
pub fn gdrive_disconnect(app: AppHandle, st: State<'_, AppState>) -> AppResult<SyncStatus> {
    st.sync.disconnect_gdrive(&st.vault)?;
    let _ = app.emit("sync-status", ());
    Ok(st.sync.status(&st.vault))
}

#[tauri::command]
pub async fn sync_now(
    app: AppHandle,
    st: State<'_, AppState>,
    password: Option<String>,
) -> AppResult<SyncReport> {
    let r = st.sync.sync_now(&app, &st.vault, password).await?;
    audit(
        &st,
        "sync",
        "",
        &format!(
            "pushed={} changed={} files={}",
            r.pushed, r.changed_local, r.merged_files
        ),
    );
    Ok(r)
}

#[tauri::command]
pub async fn sync_probe(st: State<'_, AppState>) -> AppResult<RemoteProbe> {
    st.sync.probe(&st.vault).await
}

#[tauri::command]
pub async fn sync_restore(
    app: AppHandle,
    st: State<'_, AppState>,
    password: String,
) -> AppResult<()> {
    st.sync.restore(&st.vault, password).await?;
    crate::on_unlocked(&app).await;
    Ok(())
}

#[tauri::command]
pub fn kind_schemas() -> Vec<kinds::KindSchema> {
    kinds::all()
}

// ---------- ~/.ssh/config import ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigHost {
    #[serde(flatten)]
    pub host: sshconfig::SshHost,
    pub key_exists: bool,
    pub existing_id: Option<String>,
    pub existing_project: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigScan {
    pub path: String,
    pub found: bool,
    pub hosts: Vec<SshConfigHost>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshImportReport {
    pub created: usize,
    pub updated: usize,
}

fn ssh_config_path(path: Option<String>) -> AppResult<PathBuf> {
    match path.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()) {
        Some(p) => Ok(PathBuf::from(p)),
        None => sshconfig::default_path(),
    }
}

#[tauri::command]
pub fn ssh_config_scan(st: State<'_, AppState>, path: Option<String>) -> AppResult<SshConfigScan> {
    let path = ssh_config_path(path)?;
    let shown = path.to_string_lossy().into_owned();
    if !path.is_file() {
        return Ok(SshConfigScan {
            path: shown,
            found: false,
            hosts: Vec::new(),
        });
    }
    let parsed = sshconfig::load(&path)?;
    let hosts = st.vault.read(|u| {
        Ok(parsed
            .into_iter()
            .map(|h| {
                let existing = sshconfig::find_existing(&h, u.items.values());
                SshConfigHost {
                    key_exists: h.key_path.is_empty()
                        || std::path::Path::new(&h.key_path).is_file(),
                    existing_id: existing.map(|i| i.id.clone()),
                    existing_project: existing
                        .and_then(|i| u.projects.get(&i.project_id))
                        .map(|p| p.name.clone()),
                    host: h,
                }
            })
            .collect())
    })?;
    Ok(SshConfigScan {
        path: shown,
        found: true,
        hosts,
    })
}

/// Import the chosen aliases into `project_id`. Hosts already in the vault are
/// updated in place (connection fields only; secrets, notes and tags are kept).
#[tauri::command]
pub fn ssh_config_import(
    st: State<'_, AppState>,
    path: Option<String>,
    project_id: String,
    section: String,
    aliases: Vec<String>,
) -> AppResult<SshImportReport> {
    let path = ssh_config_path(path)?;
    let parsed = sshconfig::load(&path)?;
    let section = if section.trim().is_empty() {
        "Hosting".to_string()
    } else {
        section.trim().to_string()
    };
    let mut report = SshImportReport {
        created: 0,
        updated: 0,
    };
    for h in parsed
        .iter()
        .filter(|h| aliases.iter().any(|a| a == &h.alias))
    {
        let existing = st.vault.read(|u| {
            u.project(&project_id)?;
            Ok(sshconfig::find_existing(h, u.items.values()).cloned())
        })?;
        let values = [
            ("host", h.host.as_str()),
            ("port", h.port.as_str()),
            ("user", h.user.as_str()),
            ("key_path", h.key_path.as_str()),
            ("jump_host", h.jump_host.as_str()),
        ];
        let item = match existing {
            Some(mut item) => {
                // The config only adds or corrects values; it never blanks one.
                for (key, value) in values.into_iter().filter(|(_, v)| !v.is_empty()) {
                    match item.fields.iter_mut().find(|f| f.key == key) {
                        Some(f) => f.value = value.to_string(),
                        None => item.fields.push(kinds::field("ssh", key, value)),
                    }
                }
                report.updated += 1;
                item
            }
            None => {
                let mut item = kinds::new_item("ssh", &project_id, &h.alias, &section);
                item.fields = values
                    .iter()
                    .filter(|(_, v)| !v.is_empty())
                    .map(|(k, v)| kinds::field("ssh", k, v))
                    .collect();
                item.tags = vec!["ssh-config".into()];
                item.notes = sshconfig::notes_for(h);
                report.created += 1;
                item
            }
        };
        st.vault.save_item(item)?;
    }
    audit(
        &st,
        "import_ssh_config",
        &project_name(&st, &project_id),
        &format!("{} mới, {} cập nhật", report.created, report.updated),
    );
    Ok(report)
}
