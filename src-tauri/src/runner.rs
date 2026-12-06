//! Launching terminals and running captured processes (scripts, ssh exec, wrangler).

use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{oneshot, watch};

use crate::error::{AppError, AppResult, other};
use crate::model::{Item, now_ms};
use crate::secure_fs;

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
    /// Search strings and their replacement markers for captured output.
    pub redact: Vec<(String, String)>,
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

    fn finish(&self, id: &str, code: Option<i32>, redactions: &[(String, String)]) {
        if let Ok(mut m) = self.runs.lock() {
            if let Some(e) = m.get_mut(id) {
                e.info.output = redact_output(&e.info.output, redactions);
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
        self.start_with_key_guard(app, spec, timeout, None)
    }

    /// Start a captured run while retaining a one-shot key until its child exits.
    pub fn start_with_key_guard(
        self: &Arc<Self>,
        app: &AppHandle,
        spec: RunSpec,
        timeout: Option<Duration>,
        key_guard: Option<OneShotKeyGuard>,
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
        let mut runs = self.runs.lock().map_err(|_| other("lock poisoned"))?;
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
        runs.insert(
            id.clone(),
            RunEntry {
                info: info.clone(),
                kill: Some(kill_tx),
            },
        );
        drop(runs);
        let _ = app.emit("run-started", &info);

        let (res_tx, res_rx) = watch::channel::<Option<RunResult>>(None);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let redactions = spec.redact.clone();
        let out_task = stdout.map(|s| {
            tauri::async_runtime::spawn(pump(
                s,
                self.clone(),
                app.clone(),
                id.clone(),
                "stdout",
                redactions.clone(),
            ))
        });
        let err_task = stderr.map(|s| {
            tauri::async_runtime::spawn(pump(
                s,
                self.clone(),
                app.clone(),
                id.clone(),
                "stderr",
                redactions.clone(),
            ))
        });

        let mgr = self.clone();
        let app2 = app.clone();
        let id2 = id.clone();
        tauri::async_runtime::spawn(async move {
            let (status, timed_out) = wait_child(child, timeout, kill_rx).await;
            drop(key_guard);
            let stdout = match out_task {
                Some(t) => t.await.unwrap_or_default(),
                None => String::new(),
            };
            let stderr = match err_task {
                Some(t) => t.await.unwrap_or_default(),
                None => String::new(),
            };
            let code = status.and_then(|s| s.code());
            let stdout = redact_output(&stdout, &redactions);
            let stderr = redact_output(&stderr, &redactions);
            mgr.finish(&id2, code, &redactions);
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
    redactions: Vec<(String, String)>,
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
                chunk = redact_output(&chunk, &redactions);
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
        chunk = redact_output(&chunk, &redactions);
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
    redact_output(&all, &redactions)
}

async fn wait_child(
    mut child: tokio::process::Child,
    timeout: Option<Duration>,
    kill_rx: oneshot::Receiver<()>,
) -> (Option<ExitStatus>, bool) {
    let deadline = async {
        match timeout {
            Some(t) => tokio::time::sleep(t).await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        result = child.wait() => {
            let status = match result {
                Ok(status) => Some(status),
                Err(_) => {
                    let _ = child.kill().await;
                    child.wait().await.ok()
                }
            };
            (status, false)
        }
        _ = kill_rx => {
            let _ = child.kill().await;
            (child.wait().await.ok(), false)
        }
        _ = deadline => {
            let _ = child.kill().await;
            (child.wait().await.ok(), true)
        }
    }
}

pub fn ssh_key_line_redactions(content: &str) -> Vec<(String, String)> {
    content
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.len() >= 16 && !line.starts_with("-----BEGIN") && !line.starts_with("-----END")
        })
        .map(|line| (line.to_string(), "<redacted-key>".to_string()))
        .collect()
}

fn redact_output(output: &str, redactions: &[(String, String)]) -> String {
    redactions
        .iter()
        .fold(output.to_string(), |text, (needle, replacement)| {
            if needle.is_empty() {
                text
            } else {
                text.replace(needle, replacement)
            }
        })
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
    ssh_target_with_lifetime(item, runtime_dir, false).map(|(target, _)| target)
}

/// Resolve an SSH target and materialize any vault key at a unique one-shot path.
pub fn ssh_target_one_shot(
    item: &Item,
    runtime_dir: &Path,
) -> AppResult<(SshTarget, Option<OneShotKeyGuard>)> {
    ssh_target_with_lifetime(item, runtime_dir, true)
}

/// Resolve the identity file used for a local run, materializing vault keys for one run only.
pub fn ssh_identity_for_run(
    item: &Item,
    runtime_dir: &Path,
) -> AppResult<(PathBuf, Option<OneShotKeyGuard>)> {
    if let Some(path) = item.field("key_path") {
        return Ok((PathBuf::from(path), None));
    }
    if let Some(content) = item.field("private_key") {
        let (path, guard) = materialize_one_shot_key(runtime_dir, content)?;
        return Ok((path, Some(guard)));
    }
    Err(AppError::Invalid(
        "SSH item không có private key hoặc key_path".into(),
    ))
}

fn ssh_target_with_lifetime(
    item: &Item,
    runtime_dir: &Path,
    one_shot: bool,
) -> AppResult<(SshTarget, Option<OneShotKeyGuard>)> {
    let host = item
        .field("host")
        .ok_or_else(|| AppError::Invalid("SSH item thiếu host".into()))?;
    let user = item.field("user").or_else(|| item.field("username"));
    let user_host = match user {
        Some(u) => format!("{u}@{host}"),
        None => host.to_string(),
    };
    let mut args: Vec<String> = Vec::new();
    let mut key_guard = None;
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
        let path = if one_shot {
            let (path, guard) = materialize_one_shot_key(runtime_dir, content)?;
            key_guard = Some(guard);
            path
        } else {
            materialize_key(runtime_dir, &item.id, content)?
        };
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
    Ok((
        SshTarget {
            user_host,
            args,
            has_key,
            password: item.field("password").map(String::from),
        },
        key_guard,
    ))
}

/// Write a vault-stored private key to the runtime dir (wiped on lock / exit).
fn materialize_key(runtime_dir: &Path, item_id: &str, content: &str) -> AppResult<PathBuf> {
    let safe_id: String = item_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    materialize_named_key(runtime_dir, &format!("{safe_id}.key"), content)
}

fn materialize_one_shot_key(
    runtime_dir: &Path,
    content: &str,
) -> AppResult<(PathBuf, OneShotKeyGuard)> {
    let filename = format!("exec-{}.key", uuid::Uuid::new_v4());
    let path = materialize_named_key(runtime_dir, &filename, content)?;
    Ok((path.clone(), OneShotKeyGuard { path }))
}

fn materialize_named_key(runtime_dir: &Path, filename: &str, content: &str) -> AppResult<PathBuf> {
    let dir = runtime_dir.join("keys");
    secure_fs::ensure_private_dir(&dir)?;
    let path = dir.join(filename);
    let mut file = secure_fs::prepare_private_file(&path)?;
    let mut normalized = content.replace("\r\n", "\n");
    if !normalized.ends_with('\n') {
        normalized.push('\n');
    }
    file.seek(SeekFrom::Start(0))?;
    file.write_all(normalized.as_bytes())?;
    Ok(path)
}

/// Owns a one-shot SSH key file and wipes it when the captured child has exited.
pub struct OneShotKeyGuard {
    path: PathBuf,
}

impl Drop for OneShotKeyGuard {
    fn drop(&mut self) {
        wipe_key_file(&self.path);
    }
}

fn wipe_key_file(path: &Path) {
    if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(path)
        && let Ok(metadata) = file.metadata()
    {
        let mut remaining = metadata.len();
        let zeros = [0u8; 8192];
        if file.seek(SeekFrom::Start(0)).is_ok() {
            while remaining > 0 {
                let count = remaining.min(zeros.len() as u64) as usize;
                if file.write_all(&zeros[..count]).is_err() {
                    break;
                }
                remaining -= count as u64;
            }
        }
    }
    let _ = std::fs::remove_file(path);
}

pub fn wipe_runtime(runtime_dir: &Path) {
    let keys = runtime_dir.join("keys");
    if let Ok(entries) = std::fs::read_dir(&keys) {
        for e in entries.flatten() {
            wipe_key_file(&e.path());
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
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use super::{
        clean_clixml, materialize_key, materialize_one_shot_key, redact_output,
        ssh_identity_for_run, ssh_key_line_redactions, wait_child,
    };
    use crate::error::AppError;
    use crate::model::{Field, Item};

    struct TempRuntime(PathBuf);

    impl TempRuntime {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("devhub-ssh-acl-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).expect("create temporary runtime directory");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRuntime {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn assert_normalized_key(path: &Path) {
        assert_eq!(
            std::fs::read(path).expect("read materialized key"),
            b"private key\nsecond line\n"
        );
    }

    fn ssh_item(fields: &[(&str, &str)]) -> Item {
        Item {
            id: "ssh-test".into(),
            project_id: "project-test".into(),
            linked_project_ids: vec![],
            kind: "ssh".into(),
            title: "VPS test".into(),
            section: String::new(),
            tags: vec![],
            fields: fields
                .iter()
                .map(|(key, value)| Field {
                    key: (*key).into(),
                    label: String::new(),
                    value: (*value).into(),
                    secret: false,
                    ftype: String::new(),
                    has_value: false,
                })
                .collect(),
            notes: String::new(),
            agent_hidden: false,
            favorite: false,
            created_at: 0,
            updated_at: 0,
        }
    }

    #[test]
    fn strips_progress_and_decodes_errors() {
        let raw = "#< CLIXML\n<Objs Version=\"1.1.0.1\"><Obj S=\"progress\" RefId=\"0\"><TN/></Obj><S S=\"Error\">boom &amp; bust_x000D__x000A_</S></Objs>";
        assert_eq!(clean_clixml(raw), "boom & bust\n");
        assert_eq!(clean_clixml("plain\n"), "plain\n");
    }

    #[test]
    fn identity_resolution_materializes_vault_keys_and_wipes_on_guard_drop() {
        let runtime = TempRuntime::new();
        let item = ssh_item(&[("private_key", "private key\nsecond line")]);
        let (path, guard) = ssh_identity_for_run(&item, runtime.path()).expect("one-shot identity");
        assert!(path.is_file());
        assert_normalized_key(&path);
        #[cfg(windows)]
        assert_protected_key_acl(&path, false);
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn identity_resolution_passes_owner_path_through_without_writing_a_file() {
        let runtime = TempRuntime::new();
        let owner_path = runtime.path().join("owner-key");
        let item = ssh_item(&[("key_path", owner_path.to_string_lossy().as_ref())]);
        let (path, guard) = ssh_identity_for_run(&item, runtime.path()).expect("owner path");
        assert_eq!(path, owner_path);
        assert!(guard.is_none());
        assert!(!runtime.path().join("keys").exists());
    }

    #[test]
    fn identity_resolution_rejects_items_without_a_key() {
        let runtime = TempRuntime::new();
        let item = ssh_item(&[("host", "example.test")]);
        assert!(matches!(
            ssh_identity_for_run(&item, runtime.path()),
            Err(AppError::Invalid(_))
        ));
        assert!(!runtime.path().join("keys").exists());
    }

    #[test]
    fn redaction_covers_both_separator_variants_and_paths_split_across_chunks() {
        let windows_path = r"C:\runtime\keys\exec-1.key";
        let slash_path = windows_path.replace('\\', "/");
        let redactions = vec![
            (windows_path.to_string(), "<ssh-identity>".to_string()),
            (slash_path.clone(), "<ssh-identity>".to_string()),
        ];
        assert_eq!(redact_output(windows_path, &redactions), "<ssh-identity>");
        assert_eq!(redact_output(&slash_path, &redactions), "<ssh-identity>");

        let chunks = ["missing identity: C:\\runtime\\keys\\", "exec-1.key"];
        let complete = chunks.concat();
        assert_eq!(
            redact_output(&complete, &redactions),
            "missing identity: <ssh-identity>"
        );
    }

    #[test]
    fn key_body_lines_are_redacted_from_crlf_output_but_markers_remain() {
        let key = concat!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n",
            "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZWQyNTUxOQAAACB1\n",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n",
            "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo9PQ==\n",
            "-----END OPENSSH PRIVATE KEY-----\n",
        );
        let redactions = ssh_key_line_redactions(key);
        assert_eq!(redactions.len(), 3);
        assert!(
            redactions
                .iter()
                .all(|(_, marker)| marker == "<redacted-key>")
        );

        let crlf_output = key.replace('\n', "\r\n");
        let redacted = redact_output(&crlf_output, &redactions);
        assert_eq!(
            redacted,
            concat!(
                "-----BEGIN OPENSSH PRIVATE KEY-----\r\n",
                "<redacted-key>\r\n",
                "<redacted-key>\r\n",
                "<redacted-key>\r\n",
                "-----END OPENSSH PRIVATE KEY-----\r\n",
            )
        );
    }

    fn child_command(script: &str) -> tokio::process::Command {
        #[cfg(windows)]
        {
            let mut command = tokio::process::Command::new("powershell.exe");
            command.args(["-NoProfile", "-NonInteractive", "-Command", script]);
            command
        }
        #[cfg(unix)]
        {
            let mut command = tokio::process::Command::new("sh");
            command.args(["-c", script]);
            command
        }
    }

    async fn assert_guard_wiped_after_wait(
        script: &str,
        timeout: Option<Duration>,
        send_kill: bool,
        expected_code: Option<Option<i32>>,
        expected_timeout: bool,
    ) {
        let runtime = TempRuntime::new();
        let item = ssh_item(&[("private_key", "private key")]);
        let (key_path, guard) = ssh_identity_for_run(&item, runtime.path()).expect("identity");
        let child = child_command(script).spawn().expect("spawn child process");
        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel();
        let kill_task = if send_kill {
            Some(tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let _ = kill_tx.send(());
            }))
        } else {
            None
        };
        let (status, timed_out) = wait_child(child, timeout, kill_rx).await;
        if let Some(task) = kill_task {
            task.await.expect("send kill signal");
        }
        drop(guard);
        assert!(!key_path.exists());
        assert_eq!(timed_out, expected_timeout);
        if let Some(expected) = expected_code {
            assert_eq!(status.and_then(|status| status.code()), expected);
        } else {
            assert!(status.is_some());
        }
    }

    #[cfg(any(unix, windows))]
    #[tokio::test]
    async fn one_shot_guard_is_wiped_after_exit_failure_timeout_and_kill() {
        assert_guard_wiped_after_wait("exit 0", None, false, Some(Some(0)), false).await;
        assert_guard_wiped_after_wait("exit 3", None, false, Some(Some(3)), false).await;
        #[cfg(windows)]
        let sleeper = "Start-Sleep -Seconds 10";
        #[cfg(unix)]
        let sleeper = "exec sleep 10";
        assert_guard_wiped_after_wait(sleeper, Some(Duration::from_millis(300)), false, None, true)
            .await;
        assert_guard_wiped_after_wait(sleeper, None, true, None, false).await;
    }

    #[cfg(unix)]
    #[test]
    fn private_key_permissions_are_set_and_repaired() {
        use std::os::unix::fs::PermissionsExt;

        let runtime = TempRuntime::new();
        let path = materialize_key(runtime.path(), "item-1", "private key\r\nsecond line")
            .expect("materialize key");
        let keys = runtime.path().join("keys");
        assert_eq!(
            std::fs::metadata(keys).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_normalized_key(&path);

        std::fs::set_permissions(&keys, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        materialize_key(runtime.path(), "item-1", "private key\r\nsecond line")
            .expect("repair key permissions");
        assert_eq!(
            std::fs::metadata(keys).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[cfg(windows)]
    fn assert_protected_key_acl(path: &Path, directory: bool) {
        use crate::secure_fs::windows::{
            access_allowed_ace_type, current_user_sid, file_all_access, inherit_flags,
            inherited_flag, inspect_dacl,
        };

        let info = inspect_dacl(path).expect("read key ACL");
        assert!(info.protected, "DACL must be protected");
        assert_eq!(info.aces.len(), 2, "DACL must contain exactly two ACEs");
        let user_sid = current_user_sid().expect("get current user SID");
        let mut seen = Vec::new();
        for ace in info.aces {
            assert_eq!(ace.ace_type, access_allowed_ace_type());
            assert_eq!(ace.mask, file_all_access());
            assert_eq!(ace.flags & inherited_flag(), 0);
            assert_eq!(ace.flags, if directory { inherit_flags() } else { 0 });
            seen.push(ace.sid.expect("access allowed ACE SID"));
        }
        seen.sort();
        let mut expected = vec![user_sid, "S-1-5-18".to_string()];
        expected.sort();
        assert_eq!(seen, expected);
    }

    #[cfg(windows)]
    #[test]
    fn fresh_key_directory_and_file_have_exact_protected_dacls() {
        let runtime = TempRuntime::new();
        let path = materialize_key(runtime.path(), "item-1", "private key\r\nsecond line")
            .expect("materialize key");
        assert_normalized_key(&path);
        assert_protected_key_acl(&runtime.path().join("keys"), true);
        assert_protected_key_acl(&path, false);
    }

    #[cfg(windows)]
    #[test]
    fn materialization_repairs_broader_directory_and_file_dacls() {
        use crate::secure_fs::windows::{inspect_dacl, set_test_dacl};

        let runtime = TempRuntime::new();
        let keys = runtime.path().join("keys");
        std::fs::create_dir_all(&keys).expect("create keys directory");
        set_test_dacl(&keys, true, true).expect("set broad directory DACL");
        let path = keys.join("item-1.key");
        std::fs::write(&path, b"old private key").expect("create old key file");
        set_test_dacl(&path, false, true).expect("set broad file DACL");
        assert_eq!(inspect_dacl(&path).unwrap().aces.len(), 3);

        let path = materialize_key(runtime.path(), "item-1", "private key\r\nsecond line")
            .expect("repair and materialize key");
        assert_protected_key_acl(&keys, true);
        assert_protected_key_acl(&path, false);
        assert_normalized_key(&path);
    }

    #[cfg(windows)]
    #[test]
    fn materialization_preserves_manual_workaround_dacl() {
        use crate::secure_fs::windows::{inspect_dacl, set_test_dacl};

        let runtime = TempRuntime::new();
        let keys = runtime.path().join("keys");
        std::fs::create_dir_all(&keys).expect("create keys directory");
        set_test_dacl(&keys, true, false).expect("set manual-workaround DACL");
        let before = inspect_dacl(&keys).expect("read manual-workaround DACL");
        let path = materialize_key(runtime.path(), "item-1", "private key\r\nsecond line")
            .expect("materialize key in protected directory");
        let after = inspect_dacl(&keys).expect("read repaired DACL");
        assert_eq!(before.protected, after.protected);
        assert_eq!(before.aces.len(), after.aces.len());
        assert_protected_key_acl(&keys, true);
        assert_protected_key_acl(&path, false);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn one_shot_key_guard_uses_unique_path_and_preserves_interactive_key() {
        let runtime = TempRuntime::new();
        let interactive = materialize_key(runtime.path(), "item-1", "private key")
            .expect("materialize interactive key");
        let (first_path, first_guard) =
            materialize_one_shot_key(runtime.path(), "private key").expect("first one-shot key");
        let (second_path, second_guard) =
            materialize_one_shot_key(runtime.path(), "private key").expect("second one-shot key");
        assert_ne!(first_path, second_path);
        assert_ne!(first_path, interactive);
        assert_ne!(second_path, interactive);
        assert!(first_path.is_file());
        assert!(second_path.is_file());
        #[cfg(windows)]
        {
            assert_protected_key_acl(&first_path, false);
            assert_protected_key_acl(&second_path, false);
        }
        drop(first_guard);
        assert!(!first_path.exists());
        assert!(interactive.is_file());
        drop(second_guard);
        assert!(!second_path.exists());
        assert!(interactive.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn one_shot_key_file_is_mode_0600() {
        use std::os::unix::fs::PermissionsExt;

        let runtime = TempRuntime::new();
        let (path, guard) =
            materialize_one_shot_key(runtime.path(), "private key").expect("one-shot key");
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        drop(guard);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires ssh-keygen on PATH and validates Windows OpenSSH ACL handling"]
    fn windows_openssh_accepts_materialized_ed25519_key() {
        use std::process::Command;

        fn path_ssh_keygen() -> Option<PathBuf> {
            let path = std::env::var_os("PATH")?;
            std::env::split_paths(&path)
                .flat_map(|dir| [dir.join("ssh-keygen.exe"), dir.join("ssh-keygen")])
                .find(|candidate| candidate.is_file())
        }

        let windows_root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .map(PathBuf::from);
        let system_ssh_keygen = windows_root
            .map(|root| root.join("System32").join("OpenSSH").join("ssh-keygen.exe"))
            .filter(|path| path.is_file());
        let ssh_keygen = system_ssh_keygen.or_else(path_ssh_keygen);
        let ssh_keygen = match ssh_keygen {
            Some(path) => path,
            None => PathBuf::from("ssh-keygen"),
        };
        eprintln!("using ssh-keygen: {}", ssh_keygen.display());

        let runtime = TempRuntime::new();
        let source = runtime.path().join("src");
        let generated = Command::new(&ssh_keygen)
            .args(["-q", "-t", "ed25519", "-N", ""])
            .arg("-f")
            .arg(&source)
            .output();
        match generated {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("skipped: selected ssh-keygen binary is unavailable");
                return;
            }
            Err(error) => panic!("could not run ssh-keygen: {error}"),
            Ok(output) => assert!(
                output.status.success(),
                "ssh-keygen failed to generate key: {}",
                String::from_utf8_lossy(&output.stderr)
            ),
        }
        let content = std::fs::read_to_string(&source).expect("read generated private key");
        let materialized = materialize_key(runtime.path(), "generated", &content)
            .expect("materialize generated key");
        let accepted = Command::new(&ssh_keygen)
            .arg("-y")
            .arg("-f")
            .arg(&materialized)
            .output()
            .expect("run ssh-keygen to read materialized key");
        assert!(
            accepted.status.success(),
            "ssh-keygen rejected the protected materialized key: {}",
            String::from_utf8_lossy(&accepted.stderr)
        );

        let unprotected = runtime.path().join("unprotected.key");
        std::fs::write(&unprotected, &content).expect("write negative-control key");
        crate::secure_fs::windows::set_test_dacl(&unprotected, false, true)
            .expect("add Everyone read ACE to negative-control key");
        let rejected = Command::new(&ssh_keygen)
            .arg("-y")
            .arg("-f")
            .arg(&unprotected)
            .output()
            .expect("run ssh-keygen against negative-control key");
        assert!(
            !rejected.status.success(),
            "selected ssh-keygen does not check file permissions, so the positive result means nothing"
        );
    }
}
