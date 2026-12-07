mod agent;
mod agent_write;
mod bridge;
mod clipboard;
mod cloudflare;
mod commands;
mod crypto;
mod error;
mod gdrive;
mod kinds;
mod model;
mod monitor;
mod password;
mod runner;
mod screen_guard;
mod secure_fs;
mod sshconfig;
mod store;
mod sync;
mod totp;
mod vault;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, RunEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::agent::Approvals;
use crate::bridge::Bridge;
use crate::error::{AppResult, other};
use crate::runner::RunManager;
use crate::screen_guard::ScreenGuard;
use crate::store::Store;
use crate::sync::SyncManager;
use crate::vault::Vault;

const MCP_SCRIPT: &str = include_str!("../../agent/devhub-mcp.mjs");

pub struct AppState {
    pub vault: Arc<Vault>,
    pub runs: Arc<RunManager>,
    pub approvals: Arc<Approvals>,
    pub bridge: Bridge,
    pub sync: Arc<SyncManager>,
    pub screen_guard: ScreenGuard,
    pub data_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub mcp_script: PathBuf,
}

/// Non-secret bridge config kept in plaintext so the bridge can start before unlock.
#[derive(Serialize, Deserialize)]
struct BridgeCfg {
    enabled: bool,
    port: u16,
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn register_shortcut(app: &AppHandle, accel: &str) -> AppResult<()> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    if accel.trim().is_empty() {
        return Ok(());
    }
    gs.register(accel)
        .map_err(|e| other(format!("không đăng ký được phím tắt '{accel}': {e}")))
}

pub fn lock_now(app: &AppHandle) {
    let st = app.state::<AppState>();
    st.vault.lock();
    st.approvals.deny_all();
    st.approvals.revoke_grants();
    runner::wipe_runtime(&st.runtime_dir);
    let _ = app.emit("vault-locked", ());
}

pub async fn apply_bridge(app: &AppHandle) {
    let st = app.state::<AppState>();
    let cfg = st
        .vault
        .read(|u| {
            Ok(BridgeCfg {
                enabled: u.settings.bridge_enabled,
                port: u.settings.bridge_port,
            })
        })
        .ok()
        .or_else(|| {
            st.vault
                .store()
                .get_meta("bridge")
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice(&b).ok())
        })
        .unwrap_or(BridgeCfg {
            enabled: true,
            port: 47821,
        });
    if let Ok(bytes) = serde_json::to_vec(&cfg) {
        let _ = st.vault.store().set_meta("bridge", &bytes);
    }
    if !cfg.enabled {
        st.bridge.stop(&st.data_dir);
        let _ = app.emit("bridge-changed", ());
        return;
    }
    if let Some(p) = st.bridge.port()
        && (cfg.port..cfg.port.saturating_add(20)).contains(&p)
    {
        return;
    }
    if let Err(e) = st
        .bridge
        .start(
            app.clone(),
            st.vault.clone(),
            st.runs.clone(),
            st.approvals.clone(),
            st.data_dir.clone(),
            st.runtime_dir.clone(),
            cfg.port,
        )
        .await
    {
        eprintln!("[devhub] bridge start failed: {e}");
    }
    let _ = app.emit("bridge-changed", ());
}

pub async fn run_all_checks(app: &AppHandle) -> AppResult<usize> {
    let st = app.state::<AppState>();
    let items = st.vault.read(|u| {
        Ok(u.items
            .values()
            .filter(|i| monitor::is_checkable(i))
            .cloned()
            .collect::<Vec<_>>())
    })?;
    let mut done = 0usize;
    for chunk in items.chunks(4) {
        let mut set = tokio::task::JoinSet::new();
        for item in chunk {
            let item = item.clone();
            set.spawn(async move { monitor::check_item(&item).await });
        }
        while let Some(res) = set.join_next().await {
            if let Ok(r) = res {
                let _ = st.vault.save_check(r);
                done += 1;
            }
        }
        let _ = app.emit("checks-updated", ());
    }
    let _ = st
        .vault
        .update_settings(|s| s.last_check_at = model::now_ms());
    let _ = app.emit("checks-updated", ());
    Ok(done)
}

pub async fn on_unlocked(app: &AppHandle) {
    let st = app.state::<AppState>();
    let (accel, last_check) = st
        .vault
        .read(|u| Ok((u.settings.global_shortcut.clone(), u.settings.last_check_at)))
        .unwrap_or_default();
    let _ = register_shortcut(app, &accel);
    screen_guard::apply(app);
    st.sync.persist_pending(&st.vault);
    apply_bridge(app).await;
    let _ = app.emit("vault-unlocked", ());
    if sync::load_config(&st.vault).provider != sync::Provider::None {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            let st = app2.state::<AppState>();
            let _ = st.sync.sync_now(&app2, &st.vault, None).await;
        });
    }
    if model::now_ms() - last_check > 12 * 3600 * 1000 {
        let app2 = app.clone();
        tauri::async_runtime::spawn(async move {
            let _ = run_all_checks(&app2).await;
        });
    }
}

fn spawn_autolock(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10)).await;
            let st = app.state::<AppState>();
            let minutes = st
                .vault
                .read(|u| Ok(u.settings.auto_lock_minutes))
                .unwrap_or(0);
            if minutes > 0 && st.vault.idle_secs() > u64::from(minutes) * 60 {
                lock_now(&app);
            }
        }
    });
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    // DEVHUB_DATA_DIR lets you run a second, isolated vault (testing / separate profile).
    let data_dir = match std::env::var_os("DEVHUB_DATA_DIR") {
        Some(d) => PathBuf::from(d),
        None => app.path().app_data_dir()?,
    };
    let runtime_dir = data_dir.join("runtime");
    std::fs::create_dir_all(&runtime_dir)?;
    runner::wipe_runtime(&runtime_dir);

    let agent_dir = data_dir.join("agent");
    std::fs::create_dir_all(&agent_dir)?;
    let mcp_script = agent_dir.join("devhub-mcp.mjs");
    std::fs::write(&mcp_script, MCP_SCRIPT)?;

    let store = Store::open(&data_dir.join("vault.db"))?;
    app.manage(AppState {
        vault: Arc::new(Vault::new(store)),
        runs: Arc::new(RunManager::default()),
        approvals: Arc::new(Approvals::default()),
        bridge: Bridge::default(),
        sync: Arc::new(SyncManager::default()),
        screen_guard: ScreenGuard::default(),
        data_dir,
        runtime_dir,
        mcp_script,
    });

    let handle = app.handle().clone();
    // The window starts protected (tauri.conf.json); drop it only if the user turned it off.
    screen_guard::apply(&handle);
    screen_guard::spawn_watch(handle.clone());
    let _ = register_shortcut(&handle, &model::Settings::default().global_shortcut);
    let h2 = handle.clone();
    tauri::async_runtime::spawn(async move { apply_bridge(&h2).await });
    sync::spawn_loop(handle.clone());
    spawn_autolock(handle);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app)
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        show_main(app);
                        let _ = app.emit("open-palette", ());
                    }
                })
                .build(),
        )
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            commands::vault_status,
            commands::vault_init,
            commands::vault_unlock,
            commands::vault_lock,
            commands::vault_change_password,
            commands::touch,
            commands::get_snapshot,
            commands::export_backup,
            commands::password_check,
            commands::save_project,
            commands::delete_project,
            commands::save_item,
            commands::delete_item,
            commands::get_item,
            commands::reveal_field,
            commands::copy_field,
            commands::copy_text,
            commands::totp_code,
            commands::save_settings,
            commands::screen_guard_status,
            commands::set_active_project,
            commands::open_url,
            commands::open_path,
            commands::open_in_editor,
            commands::open_project_terminal,
            commands::ssh_connect,
            commands::ssh_command_line,
            commands::start_run,
            commands::start_ssh_exec,
            commands::run_command_item,
            commands::list_runs,
            commands::kill_run,
            commands::clear_runs,
            commands::cf_verify,
            commands::cf_accounts,
            commands::cf_zones,
            commands::cf_dns,
            commands::cf_save_dns,
            commands::cf_delete_dns,
            commands::cf_purge,
            commands::cf_workers,
            commands::cf_pages,
            commands::check_item,
            commands::check_all,
            commands::agent_context,
            commands::list_approvals,
            commands::resolve_approval,
            commands::revoke_grants,
            commands::list_audit,
            commands::bridge_info,
            commands::restart_bridge,
            commands::sync_status,
            commands::sync_configure,
            commands::sync_detect_folders,
            commands::gdrive_connect,
            commands::gdrive_disconnect,
            commands::sync_now,
            commands::sync_probe,
            commands::sync_restore,
            commands::kind_schemas,
            commands::ssh_config_scan,
            commands::ssh_config_import,
        ])
        .build(tauri::generate_context!());

    match app {
        Ok(app) => app.run(|handle, event| {
            if let RunEvent::Exit = event {
                let st = handle.state::<AppState>();
                st.bridge.stop(&st.data_dir);
                st.vault.lock();
                runner::wipe_runtime(&st.runtime_dir);
            }
        }),
        Err(e) => eprintln!("[devhub] failed to start: {e}"),
    }
}
