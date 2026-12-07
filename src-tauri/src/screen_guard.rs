//! Screen-capture guard.
//!
//! Two layers, both controlled by `Settings::screen_guard` (on by default):
//!
//! 1. The main window is excluded from capture by the OS
//!    (`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` on Windows,
//!    `NSWindowSharingNone` on macOS). Screenshots, the Snipping Tool, OBS,
//!    and Teams / Zoom / Meet screen sharing see an empty window instead of
//!    DevHub. This needs no detection, so it also covers tools we don't know.
//! 2. A watcher looks for known capture / recording / screen-share tools and
//!    tells the UI, which covers its content until the tool exits or the user
//!    chooses to show it.
//!
//! The setting lives in the encrypted vault, and a plaintext copy in `meta`
//! lets the right state apply at startup, before unlock. The window is created
//! protected (`contentProtected` in tauri.conf.json), so nothing is exposed
//! before this code runs.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::AppState;

const META_KEY: &str = "screen_guard";
const POLL: Duration = Duration::from_millis(1500);

/// Executables that only run while something is being captured, recorded or
/// shared — not tools that idle in the tray all day (ShareX, Lightshot,
/// Greenshot, Snagit…), which would keep the app hidden for no reason.
/// Names are lowercase.
const CAPTURE_TOOLS: &[(&str, &str)] = &[
    ("screenclippinghost.exe", "Chụp vùng màn hình (Win+Shift+S)"),
    ("snippingtool.exe", "Snipping Tool"),
    ("screensketch.exe", "Snip & Sketch"),
    ("obs64.exe", "OBS Studio"),
    ("obs32.exe", "OBS Studio"),
    ("streamlabs obs.exe", "Streamlabs"),
    ("xsplit.core.exe", "XSplit"),
    ("bdcam.exe", "Bandicam"),
    ("camrecorder.exe", "Camtasia Recorder"),
    ("screentogif.exe", "ScreenToGif"),
    ("fraps.exe", "Fraps"),
    ("cpthost.exe", "Zoom (đang chia sẻ màn hình)"),
];

#[derive(Serialize, Deserialize)]
struct GuardCfg {
    enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardStatus {
    pub enabled: bool,
    /// Display names of capture tools running right now (empty when disabled).
    pub tools: Vec<String>,
}

pub struct ScreenGuard {
    enabled: AtomicBool,
    tools: Mutex<Vec<String>>,
}

impl Default for ScreenGuard {
    fn default() -> Self {
        Self {
            // Matches `contentProtected: true` in tauri.conf.json.
            enabled: AtomicBool::new(true),
            tools: Mutex::new(Vec::new()),
        }
    }
}

impl ScreenGuard {
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn status(&self) -> GuardStatus {
        GuardStatus {
            enabled: self.enabled(),
            tools: self.tools.lock().map(|t| t.clone()).unwrap_or_default(),
        }
    }

    /// Store the tools found by the last scan. Returns true when they changed.
    fn set_tools(&self, found: Vec<String>) -> bool {
        let Ok(mut tools) = self.tools.lock() else {
            return false;
        };
        if *tools == found {
            return false;
        }
        *tools = found;
        true
    }
}

/// Read the setting (vault when unlocked, else the plaintext copy, else on),
/// mirror it to the plaintext copy and apply it to the window.
pub fn apply(app: &AppHandle) {
    let st = app.state::<AppState>();
    let enabled = st
        .vault
        .read(|u| Ok(u.settings.screen_guard))
        .ok()
        .or_else(|| {
            st.vault
                .store()
                .get_meta(META_KEY)
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice::<GuardCfg>(&b).ok())
                .map(|c| c.enabled)
        })
        .unwrap_or(true);
    if let Ok(bytes) = serde_json::to_vec(&GuardCfg { enabled }) {
        let _ = st.vault.store().set_meta(META_KEY, &bytes);
    }
    if let Some(w) = app.get_webview_window("main")
        && let Err(e) = w.set_content_protected(enabled)
    {
        eprintln!("[devhub] content protection: {e}");
    }
    st.screen_guard.enabled.store(enabled, Ordering::Relaxed);
    if !enabled {
        st.screen_guard.set_tools(Vec::new());
    }
    let _ = app.emit("screen-guard", st.screen_guard.status());
}

/// Poll for capture tools while the guard is on; emit `screen-guard` on change.
pub fn spawn_watch(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(POLL).await;
            let enabled = app.state::<AppState>().screen_guard.enabled();
            let found = if enabled {
                tauri::async_runtime::spawn_blocking(running_capture_tools)
                    .await
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let st = app.state::<AppState>();
            // The setting may have been turned off while we were scanning.
            let found = if st.screen_guard.enabled() {
                found
            } else {
                Vec::new()
            };
            if st.screen_guard.set_tools(found) {
                let _ = app.emit("screen-guard", st.screen_guard.status());
            }
        }
    });
}

/// Display names of the known capture tools among `exe_names`, deduplicated,
/// in `CAPTURE_TOOLS` order.
fn match_capture_tools<'a>(exe_names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let running: std::collections::HashSet<String> = exe_names
        .into_iter()
        .map(|n| n.trim().to_ascii_lowercase())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for (exe, label) in CAPTURE_TOOLS {
        if running.contains(*exe) && !out.iter().any(|l| l == label) {
            out.push((*label).to_string());
        }
    }
    out
}

#[cfg(windows)]
fn running_capture_tools() -> Vec<String> {
    let names = process_names();
    match_capture_tools(names.iter().map(String::as_str))
}

#[cfg(not(windows))]
fn running_capture_tools() -> Vec<String> {
    Vec::new()
}

/// Executable names of all running processes (empty on failure).
#[cfg(windows)]
fn process_names() -> Vec<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    let mut out = Vec::new();
    // SAFETY: plain Win32 calls; the snapshot handle is closed before return
    // and the entry buffer is a properly sized, initialised PROCESSENTRY32W.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return out;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut entry) != 0;
        while ok {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            out.push(String::from_utf16_lossy(&entry.szExeFile[..len]));
            ok = Process32NextW(snap, &mut entry) != 0;
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_tools_case_insensitively() {
        let found = match_capture_tools(["explorer.exe", "OBS64.EXE", "ScreenClippingHost.exe"]);
        assert_eq!(
            found,
            vec![
                "Chụp vùng màn hình (Win+Shift+S)".to_string(),
                "OBS Studio".to_string()
            ]
        );
    }

    #[test]
    fn ignores_unrelated_and_tray_tools() {
        let found = match_capture_tools([
            "ShareX.exe",
            "Lightshot.exe",
            "Code.exe",
            "obs-browser-page.exe",
        ]);
        assert!(found.is_empty());
    }

    #[test]
    fn deduplicates_by_label() {
        let found = match_capture_tools(["obs64.exe", "obs32.exe"]);
        assert_eq!(found, vec!["OBS Studio".to_string()]);
    }

    #[cfg(windows)]
    #[test]
    fn lists_processes() {
        let names = process_names();
        assert!(!names.is_empty());
        let me = std::env::current_exe().unwrap();
        let me = me
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        assert!(names.iter().any(|n| n.to_ascii_lowercase() == me));
    }
}
