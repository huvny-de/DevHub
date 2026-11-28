//! Launching terminals and running captured processes (scripts, ssh exec, wrangler).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{oneshot, watch};

use crate::error::{AppError, AppResult, other};
use crate::model::{Item, now_ms};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

const MAX_CAPTURE: usize = 512 * 1024;

/// What to execute.
#[derive(Debug, Clone)]
pub enum Program {
    /// A PowerShell script (full shell syntax).
    PowerShell(String),
    /// A direct executable with arguments.
    Direct(String, Vec<String>),
}

#[derive(Debug, Clone)]
pub struct RunSpec {
    pub title: String,
    pub project_id: String,
    pub source: String,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub program: Program,
    /// Text shown in the UI as "the command" (never contains secrets).
    pub display: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInfo {
    pub id: String,
    pub title: String,
    pub project_id: String,
    pub source: String,
    pub display: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub exit_code: Option<i32>,
    pub output: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputEvent<'a> {
    run_id: &'a str,
    stream: &'a str,
    chunk: &'a str,
}

struct RunEntry {
    info: RunInfo,
    kill: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
pub struct RunManager {
    runs: Mutex<HashMap<String, RunEntry>>,
}

impl RunManager {
    pub fn list(&self) -> Vec<RunInfo> {
        let mut v: Vec<RunInfo> = self
            .runs
            .lock()
            .map(|m| m.values().map(|e| e.info.clone()).collect())
            .unwrap_or_default();
        v.sort_by_key(|r| std::cmp::Reverse(r.started_at));
        v
    }

    pub fn kill(&self, id: &str) -> AppResult<()> {
        let mut m = self.runs.lock().map_err(|_| other("lock poisoned"))?;
        let entry = m
            .get_mut(id)
            .ok_or_else(|| AppError::NotFound(format!("run {id}")))?;
        if let Some(tx) = entry.kill.take() {
            let _ = tx.send(());
        }
        Ok(())
    }

    pub fn clear_finished(&self) {
        if let Ok(mut m) = self.runs.lock() {
            m.retain(|_, e| e.info.finished_at.is_none());
        }
    }

    fn append(&self, id: &str, chunk: &str) {
        if let Ok(mut m) = self.runs.lock()
            && let Some(e) = m.get_mut(id)
            && e.info.output.len() < MAX_CAPTURE
        {
            e.info.output.push_str(chunk);
        }
    }

    fn finish(&self, id: &str, code: Option<i32>) {
        if let Ok(mut m) = self.runs.lock() {
            if let Some(e) = m.get_mut(id) {
                e.info.finished_at = Some(now_ms());
                e.info.exit_code = code;
                e.kill = None;
            }
            // Keep at most 50 finished runs.
            let mut finished: Vec<(String, i64)> = m
                .iter()
                .filter_map(|(k, e)| e.info.finished_at.map(|f| (k.clone(), f)))
                .collect();
            if finished.len() > 50 {
                finished.sort_by_key(|(_, f)| *f);
                for (k, _) in finished.iter().take(finished.len() - 50) {
                    m.remove(k);
                }
            }
        }
    }

    /// Start a captured run. Output is streamed to the UI via `run-output` events.
    /// Returns the run id and a receiver that resolves with the final result.
    pub fn start(
        self: &Arc<Self>,
        app: &AppHandle,
        spec: RunSpec,
        timeout: Option<Duration>,
    ) -> AppResult<(String, watch::Receiver<Option<RunResult>>)> {
        let mut cmd = build_command(&spec.program);
        if let Some(cwd) = spec.cwd.as_ref().filter(|p| p.is_dir()) {
            cmd.current_dir(cwd);
        }
        cmd.envs(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| other(format!("không chạy được lệnh: {e}")))?;
        let id = uuid::Uuid::new_v4().to_string();
        let (kill_tx, kill_rx) = oneshot::channel::<()>();
        let info = RunInfo {
            id: id.clone(),
            title: spec.title.clone(),
            project_id: spec.project_id.clone(),
            source: spec.source.clone(),
            display: spec.display.clone(),
            started_at: now_ms(),
            finished_at: None,
            exit_code: None,
            output: String::new(),
        };
        self.runs
            .lock()
            .map_err(|_| other("lock poisoned"))?
            .insert(
                id.clone(),
                RunEntry {
                    info: info.clone(),
                    kill: Some(kill_tx),
                },
            );
        let _ = app.emit("run-started", &info);

        let (res_tx, res_rx) = watch::channel::<Option<RunResult>>(None);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let out_task = stdout.map(|s| {
            tauri::async_runtime::spawn(pump(s, self.clone(), app.clone(), id.clone(), "stdout"))
        });
        let err_task = stderr.map(|s| {
            tauri::async_runtime::spawn(pump(s, self.clone(), app.clone(), id.clone(), "stderr"))
        });

        let mgr = self.clone();
        let app2 = app.clone();
        let id2 = id.clone();
        tauri::async_runtime::spawn(async move {
            let deadline = async {
                match timeout {
                    Some(t) => tokio::time::sleep(t).await,
                    None => std::future::pending::<()>().await,
                }
            };
            let mut timed_out = false;
            let status = tokio::select! {
                s = child.wait() => s.ok(),
                _ = kill_rx => { let _ = child.kill().await; child.wait().await.ok() }
                _ = deadline => { timed_out = true; let _ = child.kill().await; child.wait().await.ok() }
            };
            let stdout = match out_task {
                Some(t) => t.await.unwrap_or_default(),
                None => String::new(),
            };
            let stderr = match err_task {
                Some(t) => t.await.unwrap_or_default(),
                None => String::new(),
            };
            let code = status.and_then(|s| s.code());
            mgr.finish(&id2, code);
            let _ = app2.emit(
                "run-exit",
                serde_json::json!({ "runId": id2, "exitCode": code, "timedOut": timed_out }),
            );
            let _ = res_tx.send(Some(RunResult {
                exit_code: code,
                stdout,
                stderr,
                timed_out,
            }));
        });
        Ok((id, res_rx))
    }
}

async fn pump<R: AsyncRead + Unpin>(
    mut reader: R,
    mgr: Arc<RunManager>,
    app: AppHandle,
    id: String,
    stream: &'static str,
) -> String {
    let mut all = String::new();
    let mut buf = vec![0u8; 8192];
    let mut pending: Vec<u8> = Vec::new();
    loop {
        match reader.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                pending.extend_from_slice(&buf[..n]);
                // Emit only complete UTF-8 prefixes; keep a partial trailing sequence.
                let valid_up_to = match std::str::from_utf8(&pending) {
                    Ok(_) => pending.len(),
                    Err(e) if e.error_len().is_none() => e.valid_up_to(),
                    Err(_) => pending.len(),
                };
                let mut chunk = String::from_utf8_lossy(&pending[..valid_up_to]).into_owned();
                pending.drain(..valid_up_to);
                if stream == "stderr" {
                    chunk = clean_clixml(&chunk);
                }
                if !chunk.is_empty() {
                    mgr.append(&id, &chunk);
                    let _ = app.emit(
                        "run-output",
                        OutputEvent {
                            run_id: &id,
                            stream,
                            chunk: &chunk,
                        },
                    );
                    if all.len() < MAX_CAPTURE {
                        all.push_str(&chunk);
                    }
                }
            }
        }
    }
    if !pending.is_empty() {
        let mut chunk = String::from_utf8_lossy(&pending).into_owned();
        if stream == "stderr" {
            chunk = clean_clixml(&chunk);
        }
        mgr.append(&id, &chunk);
        let _ = app.emit(
            "run-output",
            OutputEvent {
                run_id: &id,
                stream,
                chunk: &chunk,
            },
        );
        all.push_str(&chunk);
    }
    all
}

/// PowerShell serialises non-output streams as CLIXML when stderr is redirected.
/// Drop progress records and turn error records back into plain text.
pub fn clean_clixml(chunk: &str) -> String {
    if !chunk.contains("#< CLIXML") && !chunk.contains("<Objs ") {
        return chunk.to_string();
    }
    let mut out = String::new();
    for line in chunk.split_inclusive('\n') {
        let t = line.trim();
        if t == "#< CLIXML" {
            continue;
        }
        if t.starts_with("<Objs ") {
            let mut rest = t;
            const OPEN: &str = "<S S=\"Error\">";
            while let Some(i) = rest.find(OPEN) {
                rest = &rest[i + OPEN.len()..];
                let end = rest.find("</S>").unwrap_or(rest.len());
                let text = rest[..end]
                    .replace("_x000D__x000A_", "\n")
                    .replace("_x000A_", "\n")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&apos;", "'")
                    .replace("&amp;", "&");
                out.push_str(&text);
                rest = &rest[end..];
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            continue;
        }
        out.push_str(line);
    }
    out
}

fn encode_ps(script: &str) -> String {
    let utf16: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    base64::engine::general_purpose::STANDARD.encode(utf16)
}

const PS_PRELUDE: &str = "$ErrorActionPreference='Continue'; $ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; $OutputEncoding=[Text.Encoding]::UTF8;\n";

fn build_command(program: &Program) -> tokio::process::Command {
    match program {
        Program::PowerShell(script) => {
            let mut c = tokio::process::Command::new("powershell.exe");
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
            ]);
            c.arg(encode_ps(&format!(
                "{PS_PRELUDE}{script}\nexit $LASTEXITCODE"
            )));
            c
        }
        Program::Direct(exe, args) => {
            let mut c = tokio::process::Command::new(exe);
            c.args(args);
            c
        }
    }
}

/// Single-quote a value for PowerShell.
pub fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Open a new visible PowerShell console window.
pub fn open_terminal(
    title: &str,
    cwd: Option<&Path>,
    env: &[(String, String)],
    script: &str,
) -> AppResult<()> {
    let safe_title: String = title.chars().filter(|c| !c.is_control()).collect();
    let full = format!(
        "$Host.UI.RawUI.WindowTitle = {};\n[Console]::OutputEncoding=[Text.Encoding]::UTF8;\n{}",
        ps_quote(&format!("DevHub · {safe_title}")),
        script
    );
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args([
        "-NoExit",
        "-NoLogo",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
    ])
    .arg(encode_ps(&full));
    if let Some(dir) = cwd.filter(|p| p.is_dir()) {
        cmd.current_dir(dir);
    }
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NEW_CONSOLE);
    }
    cmd.spawn()
        .map_err(|e| other(format!("không mở được terminal: {e}")))?;
    Ok(())
}

/// Resolved SSH connection parameters for an `ssh` item.
pub struct SshTarget {
    pub user_host: String,
    pub args: Vec<String>,
    pub has_key: bool,
    pub password: Option<String>,
}

pub fn ssh_target(item: &Item, runtime_dir: &Path) -> AppResult<SshTarget> {
    let host = item
        .field("host")
        .ok_or_else(|| AppError::Invalid("SSH item thiếu host".into()))?;
    let user = item.field("user").or_else(|| item.field("username"));
    let user_host = match user {
        Some(u) => format!("{u}@{host}"),
        None => host.to_string(),
    };
    let mut args: Vec<String> = Vec::new();
    if let Some(port) = item.field("port") {
        port.parse::<u16>()
            .map_err(|_| AppError::Invalid(format!("port không hợp lệ: {port}")))?;
        args.push("-p".into());
        args.push(port.into());
    }
    let mut has_key = false;
    if let Some(path) = item.field("key_path") {
        args.push("-i".into());
        args.push(path.into());
        args.push("-o".into());
        args.push("IdentitiesOnly=yes".into());
        has_key = true;
    } else if let Some(content) = item.field("private_key") {
        let path = materialize_key(runtime_dir, &item.id, content)?;
        args.push("-i".into());
        args.push(path.to_string_lossy().into_owned());
        args.push("-o".into());
        args.push("IdentitiesOnly=yes".into());
        has_key = true;
    }
    if let Some(jump) = item.field("jump_host") {
        args.push("-J".into());
        args.push(jump.into());
    }
    if let Some(extra) = item.field("extra_args") {
        args.extend(extra.split_whitespace().map(String::from));
    }
    Ok(SshTarget {
        user_host,
        args,
        has_key,
        password: item.field("password").map(String::from),
    })
}

/// Write a vault-stored private key to the runtime dir (wiped on lock / exit).
fn materialize_key(runtime_dir: &Path, item_id: &str, content: &str) -> AppResult<PathBuf> {
    let dir = runtime_dir.join("keys");
    std::fs::create_dir_all(&dir)?;
    let safe_id: String = item_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let path = dir.join(format!("{safe_id}.key"));
    let mut normalized = content.replace("\r\n", "\n");
    if !normalized.ends_with('\n') {
        normalized.push('\n');
    }
    std::fs::write(&path, normalized.as_bytes())?;
    Ok(path)
}

pub fn wipe_runtime(runtime_dir: &Path) {
    let keys = runtime_dir.join("keys");
    if let Ok(entries) = std::fs::read_dir(&keys) {
        for e in entries.flatten() {
            let p = e.path();
            if let Ok(meta) = std::fs::metadata(&p) {
                let _ = std::fs::write(&p, vec![0u8; meta.len() as usize]);
            }
            let _ = std::fs::remove_file(&p);
        }
    }
}

pub fn ssh_interactive_script(t: &SshTarget) -> String {
    let mut parts = vec!["ssh".to_string()];
    parts.extend(t.args.iter().map(|a| ps_quote(a)));
    parts.push(ps_quote(&t.user_host));
    format!("& {}", parts.join(" "))
}

pub fn ssh_exec_program(t: &SshTarget, command: &str) -> Program {
    let mut args: Vec<String> = vec![
        "-o".into(),
        "BatchMode=yes".into(),
        "-o".into(),
        "StrictHostKeyChecking=accept-new".into(),
        "-o".into(),
        "ConnectTimeout=15".into(),
    ];
    args.extend(t.args.iter().cloned());
    args.push(t.user_host.clone());
    args.push(command.to_string());
    Program::Direct("ssh".into(), args)
}

#[cfg(test)]
mod tests {
    use super::clean_clixml;

    #[test]
    fn strips_progress_and_decodes_errors() {
        let raw = "#< CLIXML\n<Objs Version=\"1.1.0.1\"><Obj S=\"progress\" RefId=\"0\"><TN/></Obj><S S=\"Error\">boom &amp; bust_x000D__x000A_</S></Objs>";
        assert_eq!(clean_clixml(raw), "boom & bust\n");
        assert_eq!(clean_clixml("plain\n"), "plain\n");
    }
}
