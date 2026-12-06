//! Local HTTP bridge (127.0.0.1 only) used by the MCP server / CLI in `agent/`.
//!
//! Auth: random bearer token written to `<data_dir>/bridge.json` on start.
//! Browser requests (any `Origin` header) are rejected to block CSRF / DNS rebinding.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tauri::AppHandle;
use tokio::sync::oneshot;

use crate::agent::{self, Approvals};
use crate::agent_write::{self, ItemInput, ProjectInput};
use crate::cloudflare::Cf;
use crate::crypto;
use crate::error::{AppError, AppResult, other};
use crate::model::{AgentPolicy, AuditEntry, Project, now_ms};
use crate::runner::{self, Program, RunManager, RunResult, RunSpec};
use crate::vault::Vault;

const MAX_TIMEOUT_SECS: u64 = 1800;
const MAX_OUTPUT: usize = 100 * 1024;

#[derive(Clone)]
pub struct Ctx {
    pub app: AppHandle,
    pub vault: Arc<Vault>,
    pub runs: Arc<RunManager>,
    pub approvals: Arc<Approvals>,
    pub runtime_dir: PathBuf,
    token: Arc<String>,
    port: u16,
}

#[derive(Default)]
pub struct Bridge {
    running: Mutex<Option<(u16, oneshot::Sender<()>)>>,
}

pub fn bridge_file(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("bridge.json")
}

impl Bridge {
    pub fn port(&self) -> Option<u16> {
        self.running
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|(p, _)| *p))
    }

    pub fn stop(&self, data_dir: &std::path::Path) {
        if let Ok(mut g) = self.running.lock()
            && let Some((_, tx)) = g.take()
        {
            let _ = tx.send(());
        }
        let _ = std::fs::remove_file(bridge_file(data_dir));
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        &self,
        app: AppHandle,
        vault: Arc<Vault>,
        runs: Arc<RunManager>,
        approvals: Arc<Approvals>,
        data_dir: PathBuf,
        runtime_dir: PathBuf,
        preferred_port: u16,
    ) -> AppResult<u16> {
        self.stop(&data_dir);
        let mut listener = None;
        for port in preferred_port..preferred_port.saturating_add(20) {
            if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                listener = Some(l);
                break;
            }
        }
        let listener =
            listener.ok_or_else(|| other("không tìm được cổng trống cho agent bridge"))?;
        let port = listener.local_addr()?.port();
        let token = crypto::random_token()?;
        let info = json!({
            "url": format!("http://127.0.0.1:{port}"),
            "port": port,
            "token": token,
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
        });
        std::fs::write(bridge_file(&data_dir), serde_json::to_vec_pretty(&info)?)?;

        let ctx = Ctx {
            app,
            vault,
            runs,
            approvals,
            runtime_dir,
            token: Arc::new(token),
            port,
        };
        let router = Router::new()
            .route("/v1/status", get(status))
            .route("/v1/projects", get(projects))
            .route("/v1/context", get(context))
            .route("/v1/ssh/exec", post(ssh_exec))
            .route("/v1/run", post(run))
            .route("/v1/wrangler", post(wrangler))
            .route("/v1/secret", post(secret))
            .route("/v1/cloudflare/zones", get(cf_zones))
            .route("/v1/cloudflare/dns", get(cf_dns))
            .route("/v1/kinds", get(kinds))
            .route("/v1/item/save", post(save_item))
            .route("/v1/item/delete", post(delete_item))
            .route("/v1/project/save", post(save_project))
            .with_state(ctx);
        let (tx, rx) = oneshot::channel::<()>();
        tauri::async_runtime::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await;
        });
        if let Ok(mut g) = self.running.lock() {
            *g = Some((port, tx));
        }
        Ok(port)
    }
}

// ---------- plumbing ----------

struct ApiErr(StatusCode, String);

impl IntoResponse for ApiErr {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "ok": false, "error": self.1 }))).into_response()
    }
}

impl From<AppError> for ApiErr {
    fn from(e: AppError) -> Self {
        let code = match &e {
            AppError::Locked => StatusCode::LOCKED,
            AppError::NotFound(_) => StatusCode::NOT_FOUND,
            AppError::Invalid(_) => StatusCode::BAD_REQUEST,
            AppError::Denied(_) => StatusCode::FORBIDDEN,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        let msg = match e {
            AppError::Locked => {
                "DevHub vault đang khóa — hãy nhờ người dùng mở khóa DevHub".to_string()
            }
            other => other.to_string(),
        };
        ApiErr(code, msg)
    }
}

type ApiResult = Result<Json<Value>, ApiErr>;

fn auth(ctx: &Ctx, headers: &HeaderMap) -> Result<(), ApiErr> {
    if headers.contains_key("origin") {
        return Err(ApiErr(
            StatusCode::FORBIDDEN,
            "browser requests are not allowed".into(),
        ));
    }
    let host_ok = headers
        .get("host")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| {
            h == format!("127.0.0.1:{}", ctx.port) || h == format!("localhost:{}", ctx.port)
        });
    if !host_ok {
        return Err(ApiErr(StatusCode::FORBIDDEN, "invalid host".into()));
    }
    let given = headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or("");
    if given.as_bytes().ct_eq(ctx.token.as_bytes()).into() {
        Ok(())
    } else {
        Err(ApiErr(StatusCode::UNAUTHORIZED, "invalid token".into()))
    }
}

fn audit(ctx: &Ctx, action: &str, project: &str, detail: &str, outcome: &str) {
    ctx.vault.audit(AuditEntry {
        ts: now_ms(),
        source: "agent".into(),
        action: action.into(),
        project: project.into(),
        detail: detail.chars().take(500).collect(),
        outcome: outcome.into(),
    });
    let _ = tauri::Emitter::emit(&ctx.app, "audit-changed", ());
}

/// Enforce the project's agent policy, asking the user when required.
async fn gate(
    ctx: &Ctx,
    project: &Project,
    action: &str,
    detail: &str,
    secret: bool,
) -> Result<(), ApiErr> {
    let allowed = match project.agent_policy {
        AgentPolicy::Off => false,
        AgentPolicy::Read => {
            audit(ctx, action, &project.name, detail, "denied (read-only)");
            return Err(ApiErr(
                StatusCode::FORBIDDEN,
                format!("project '{}' chỉ cho phép đọc (policy=read)", project.name),
            ));
        }
        AgentPolicy::Auto if !secret => true,
        AgentPolicy::Full => true,
        _ => {
            ctx.approvals
                .request(&ctx.app, project, action, detail, secret)
                .await
        }
    };
    if allowed {
        Ok(())
    } else {
        audit(ctx, action, &project.name, detail, "denied");
        Err(ApiErr(
            StatusCode::FORBIDDEN,
            "người dùng đã từ chối (hoặc hết thời gian chờ duyệt)".into(),
        ))
    }
}

fn clamp_timeout(t: Option<u64>) -> Duration {
    Duration::from_secs(t.unwrap_or(120).clamp(1, MAX_TIMEOUT_SECS))
}

fn tail(s: String) -> String {
    if s.len() <= MAX_OUTPUT {
        return s;
    }
    let mut start = s.len() - MAX_OUTPUT;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    format!("…(truncated)…\n{}", &s[start..])
}

async fn run_and_wait(
    ctx: &Ctx,
    spec: RunSpec,
    timeout: Duration,
    key_guard: Option<runner::OneShotKeyGuard>,
) -> Result<RunResult, ApiErr> {
    let (_, mut rx) = ctx
        .runs
        .start_with_key_guard(&ctx.app, spec, Some(timeout), key_guard)?;
    let res = rx
        .wait_for(|r| r.is_some())
        .await
        .map_err(|_| ApiErr(StatusCode::INTERNAL_SERVER_ERROR, "run aborted".into()))?
        .clone();
    res.ok_or_else(|| ApiErr(StatusCode::INTERNAL_SERVER_ERROR, "run aborted".into()))
}

fn exit_text(r: &RunResult) -> String {
    match (r.timed_out, r.exit_code) {
        (true, _) => "timeout".into(),
        (false, Some(c)) => format!("exit {c}"),
        (false, None) => "killed".into(),
    }
}

fn result_json(r: RunResult) -> Json<Value> {
    Json(json!({
        "ok": r.exit_code == Some(0) && !r.timed_out,
        "exitCode": r.exit_code,
        "timedOut": r.timed_out,
        "stdout": tail(r.stdout),
        "stderr": tail(r.stderr),
    }))
}

// ---------- handlers ----------

async fn status(State(ctx): State<Ctx>, headers: HeaderMap) -> ApiResult {
    auth(&ctx, &headers)?;
    let unlocked = ctx.vault.is_unlocked();
    let active = ctx
        .vault
        .read(|u| {
            Ok(u.settings
                .active_project_id
                .as_ref()
                .and_then(|id| u.projects.get(id))
                .filter(|p| p.agent_policy != AgentPolicy::Off)
                .map(|p| json!({ "id": p.id, "name": p.name, "policy": p.agent_policy })))
        })
        .ok()
        .flatten();
    Ok(Json(
        json!({ "ok": true, "unlocked": unlocked, "activeProject": active, "version": env!("CARGO_PKG_VERSION") }),
    ))
}

async fn projects(State(ctx): State<Ctx>, headers: HeaderMap) -> ApiResult {
    auth(&ctx, &headers)?;
    let list = ctx.vault.read(|u| {
        let active = u.settings.active_project_id.clone();
        let mut v: Vec<Value> = u
            .projects
            .values()
            .filter(|p| p.agent_policy != AgentPolicy::Off && !p.archived)
            .map(|p| {
                json!({
                    "id": p.id, "name": p.name, "group": p.group, "description": p.description,
                    "repoPath": p.repo_path, "policy": p.agent_policy,
                    "active": active.as_deref() == Some(p.id.as_str()),
                })
            })
            .collect();
        v.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(v)
    })?;
    Ok(Json(json!({ "ok": true, "projects": list })))
}

#[derive(Deserialize)]
struct ProjectQuery {
    project: Option<String>,
    item: Option<String>,
    zone: Option<String>,
}

async fn context(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Query(q): Query<ProjectQuery>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let (name, md) = ctx.vault.read(|u| {
        let p = agent::resolve_project(u, q.project.as_deref())?;
        Ok((p.name.clone(), agent::context_markdown(u, p)))
    })?;
    audit(&ctx, "context", &name, "", "ok");
    Ok(Json(json!({ "ok": true, "project": name, "markdown": md })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SshExecReq {
    project: Option<String>,
    target: String,
    command: String,
    timeout_sec: Option<u64>,
}

async fn ssh_exec(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Json(req): Json<SshExecReq>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let (project, item) = ctx.vault.read(|u| {
        let p = agent::resolve_project(u, req.project.as_deref())?;
        let i = agent::resolve_item(u, p, &req.target, Some("ssh"))?;
        Ok((p.clone(), i.clone()))
    })?;
    let detail = format!("ssh {} → {}", item.title, req.command);
    gate(&ctx, &project, "ssh_exec", &detail, false).await?;
    let (target, key_guard) = runner::ssh_target_one_shot(&item, &ctx.runtime_dir)?;
    let spec = RunSpec {
        title: format!("ssh {}", item.title),
        project_id: project.id.clone(),
        source: "agent".into(),
        cwd: None,
        env: vec![],
        program: runner::ssh_exec_program(&target, &req.command),
        display: format!("ssh {} {}", target.user_host, req.command),
        redact: vec![],
    };
    let r = run_and_wait(&ctx, spec, clamp_timeout(req.timeout_sec), key_guard).await?;
    audit(&ctx, "ssh_exec", &project.name, &detail, &exit_text(&r));
    Ok(result_json(r))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunReq {
    project: Option<String>,
    command: String,
    cwd: Option<String>,
    timeout_sec: Option<u64>,
    ssh_identity: Option<String>,
    identity_env: Option<Vec<String>>,
}

const DEFAULT_IDENTITY_ENV: &str = "DEVHUB_SSH_IDENTITY";

fn identity_env_names(extra: &[String]) -> AppResult<Vec<String>> {
    let mut names = vec![DEFAULT_IDENTITY_ENV.to_string()];
    let mut seen = vec![DEFAULT_IDENTITY_ENV.to_ascii_lowercase()];
    let mut extra_seen = Vec::new();
    for name in extra {
        let valid = !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && name.to_ascii_uppercase().ends_with("_IDENTITY");
        if !valid {
            return Err(AppError::Invalid(format!(
                "Tên identityEnv không hợp lệ: '{name}' (cần kết thúc bằng _IDENTITY)"
            )));
        }
        let folded = name.to_ascii_lowercase();
        if !extra_seen.contains(&folded) {
            extra_seen.push(folded.clone());
            if extra_seen.len() > 8 {
                return Err(AppError::Invalid(
                    "identityEnv chỉ được có tối đa 8 tên khác nhau".into(),
                ));
            }
        }
        if !seen.contains(&folded) {
            seen.push(folded);
            names.push(name.clone());
        }
    }
    Ok(names)
}

fn merge_identity_env(
    project_env: Vec<(String, String)>,
    identity_path: &str,
    identity_names: &[String],
) -> Vec<(String, String)> {
    let identity_keys: Vec<String> = identity_names
        .iter()
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let mut seen = Vec::new();
    let mut env = Vec::new();
    for (name, value) in project_env {
        let folded = name.to_ascii_lowercase();
        if !identity_keys.contains(&folded) && !seen.contains(&folded) {
            seen.push(folded);
            env.push((name, value));
        }
    }
    env.extend(
        identity_names
            .iter()
            .map(|name| (name.clone(), identity_path.to_string())),
    );
    env
}

fn identity_redactions(identity_path: &str) -> Vec<String> {
    let swapped: String = identity_path
        .chars()
        .map(|c| match c {
            '\\' => '/',
            '/' => '\\',
            other => other,
        })
        .collect();
    if swapped == identity_path {
        vec![identity_path.to_string()]
    } else {
        vec![identity_path.to_string(), swapped]
    }
}

fn validate_ssh_identity(identity: &str) -> AppResult<()> {
    if identity.trim().is_empty() {
        return Err(AppError::Invalid("sshIdentity không được để trống".into()));
    }
    Ok(())
}

fn run_dir(project: &Project, cwd: Option<String>) -> PathBuf {
    match cwd.filter(|c| !c.trim().is_empty()) {
        Some(c) => {
            let path = PathBuf::from(&c);
            if path.is_absolute() {
                path
            } else {
                PathBuf::from(&project.repo_path).join(path)
            }
        }
        None => PathBuf::from(&project.repo_path),
    }
}

fn ssh_identity_note(item_title: &str, identity_names: &[String]) -> String {
    format!(" · SSH key: '{item_title}' → {}", identity_names.join(", "))
}

fn ssh_identity_detail(
    dir: &std::path::Path,
    script: &str,
    item_title: &str,
    identity_names: &[String],
) -> String {
    format!(
        "[{}] {}{}",
        dir.display(),
        script,
        ssh_identity_note(item_title, identity_names)
    )
}

fn ssh_identity_display(script: &str, item_title: &str, identity_names: &[String]) -> String {
    format!(
        "{}{}",
        script,
        ssh_identity_note(item_title, identity_names)
    )
}

fn redact_identity_text(text: &str, redactions: &[String]) -> String {
    redactions.iter().fold(text.to_string(), |value, secret| {
        if secret.is_empty() {
            value
        } else {
            value.replace(secret, "<ssh-identity>")
        }
    })
}

async fn run_in_project(
    ctx: &Ctx,
    project_key: Option<&str>,
    action: &str,
    script: String,
    cwd: Option<String>,
    timeout: Option<u64>,
) -> ApiResult {
    let (project, env) = ctx.vault.read(|u| {
        let p = agent::resolve_project(u, project_key)?;
        Ok((p.clone(), u.project_env(&p.id)))
    })?;
    let dir = run_dir(&project, cwd);
    let detail = format!("[{}] {}", dir.display(), script);
    gate(ctx, &project, action, &detail, false).await?;
    let spec = RunSpec {
        title: format!("{action}: {}", script.chars().take(60).collect::<String>()),
        project_id: project.id.clone(),
        source: "agent".into(),
        cwd: Some(dir),
        env,
        program: Program::PowerShell(script.clone()),
        display: script.clone(),
        redact: vec![],
    };
    let r = run_and_wait(ctx, spec, clamp_timeout(timeout), None).await?;
    audit(ctx, action, &project.name, &detail, &exit_text(&r));
    Ok(result_json(r))
}

async fn run(State(ctx): State<Ctx>, headers: HeaderMap, Json(req): Json<RunReq>) -> ApiResult {
    auth(&ctx, &headers)?;
    if let Some(identity) = req.ssh_identity.as_deref() {
        validate_ssh_identity(identity)?;
    }
    if req.ssh_identity.is_none() && req.identity_env.is_some() {
        return Err(AppError::Invalid("identityEnv cần có sshIdentity".into()).into());
    }
    if req.ssh_identity.is_some() {
        return run_with_ssh_identity(&ctx, req).await;
    }
    run_in_project(
        &ctx,
        req.project.as_deref(),
        "run",
        req.command,
        req.cwd,
        req.timeout_sec,
    )
    .await
}

async fn run_with_ssh_identity(ctx: &Ctx, req: RunReq) -> ApiResult {
    let identity = req.ssh_identity.as_deref().unwrap_or_default();
    let (project, item, project_env) = ctx.vault.read(|u| {
        let project = agent::resolve_project(u, req.project.as_deref())?;
        let item = agent::resolve_item(u, project, identity, Some("ssh"))?;
        Ok((project.clone(), item.clone(), u.project_env(&project.id)))
    })?;
    let identity_names = identity_env_names(req.identity_env.as_deref().unwrap_or_default())?;
    if item.field("key_path").is_none() && item.field("private_key").is_none() {
        return Err(AppError::Invalid("SSH item không có private key hoặc key_path".into()).into());
    }
    let dir = run_dir(&project, req.cwd);
    let known_redactions = item
        .field("key_path")
        .map(identity_redactions)
        .unwrap_or_default();
    let detail = redact_identity_text(
        &ssh_identity_detail(&dir, &req.command, &item.title, &identity_names),
        &known_redactions,
    );
    gate(ctx, &project, "run_ssh_key", &detail, true).await?;

    let (identity_path, key_guard) = runner::ssh_identity_for_run(&item, &ctx.runtime_dir)?;
    let identity_path = identity_path.to_string_lossy().into_owned();
    let env = merge_identity_env(project_env, &identity_path, &identity_names);
    let path_redactions = identity_redactions(&identity_path);
    let mut redactions: Vec<(String, String)> = path_redactions
        .iter()
        .cloned()
        .map(|path| (path, "<ssh-identity>".into()))
        .collect();
    if item.field("key_path").is_none()
        && let Some(key_content) = item.field("private_key")
    {
        redactions.extend(runner::ssh_key_line_redactions(key_content));
    }
    let display = redact_identity_text(
        &ssh_identity_display(&req.command, &item.title, &identity_names),
        &path_redactions,
    );
    let spec = RunSpec {
        title: format!(
            "run_ssh_key: {} → {}",
            item.title,
            identity_names.join(", ")
        ),
        project_id: project.id.clone(),
        source: "agent".into(),
        cwd: Some(dir),
        env,
        program: Program::PowerShell(req.command),
        display,
        redact: redactions,
    };
    let result = run_and_wait(ctx, spec, clamp_timeout(req.timeout_sec), key_guard).await?;
    audit(
        ctx,
        "run_ssh_key",
        &project.name,
        &detail,
        &exit_text(&result),
    );
    Ok(result_json(result))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WranglerReq {
    project: Option<String>,
    args: String,
    cwd: Option<String>,
    timeout_sec: Option<u64>,
}

async fn wrangler(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Json(req): Json<WranglerReq>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let script = format!("npx --yes wrangler {}", req.args);
    run_in_project(
        &ctx,
        req.project.as_deref(),
        "wrangler",
        script,
        req.cwd,
        req.timeout_sec.or(Some(600)),
    )
    .await
}

#[derive(Deserialize)]
struct SecretReq {
    project: Option<String>,
    item: String,
    field: String,
}

async fn secret(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Json(req): Json<SecretReq>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let (project, item) = ctx.vault.read(|u| {
        let p = agent::resolve_project(u, req.project.as_deref())?;
        let i = agent::resolve_item(u, p, &req.item, None)?;
        Ok((p.clone(), i.clone()))
    })?;
    let field = item
        .fields
        .iter()
        .find(|f| f.key.eq_ignore_ascii_case(&req.field))
        .ok_or_else(|| {
            ApiErr(
                StatusCode::NOT_FOUND,
                format!("field '{}' không tồn tại", req.field),
            )
        })?;
    let detail = format!("đọc secret {}.{}", item.title, field.key);
    gate(&ctx, &project, "get_secret", &detail, true).await?;
    let outcome = if project.agent_policy == AgentPolicy::Full {
        "auto (full access)"
    } else {
        "approved"
    };
    audit(&ctx, "get_secret", &project.name, &detail, outcome);
    Ok(Json(json!({ "ok": true, "value": field.value })))
}

fn cf_for(ctx: &Ctx, q: &ProjectQuery) -> Result<(Project, Cf), ApiErr> {
    let (p, item) = ctx.vault.read(|u| {
        let p = agent::resolve_project(u, q.project.as_deref())?;
        let item = match q.item.as_deref() {
            Some(k) => agent::resolve_item(u, p, k, Some("cloudflare"))?,
            None => u
                .project_items(&p.id)
                .into_iter()
                .find(|i| i.kind == "cloudflare" && !i.agent_hidden)
                .ok_or_else(|| AppError::NotFound("project không có item Cloudflare".into()))?,
        };
        Ok((p.clone(), item.clone()))
    })?;
    Ok((p, Cf::from_item(&item)?))
}

async fn cf_zones(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Query(q): Query<ProjectQuery>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let (p, cf) = cf_for(&ctx, &q)?;
    let zones = cf.zones().await?;
    audit(&ctx, "cloudflare_zones", &p.name, "", "ok");
    let slim: Vec<Value> = zones
        .iter()
        .map(|z| json!({ "id": z["id"], "name": z["name"], "status": z["status"], "plan": z["plan"]["name"], "nameServers": z["name_servers"] }))
        .collect();
    Ok(Json(json!({ "ok": true, "zones": slim })))
}

async fn cf_dns(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Query(q): Query<ProjectQuery>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let zone_key = q
        .zone
        .clone()
        .ok_or_else(|| ApiErr(StatusCode::BAD_REQUEST, "thiếu zone".into()))?;
    let (p, cf) = cf_for(&ctx, &q)?;
    let zone_id = if zone_key.contains('.') {
        let zones = cf.zones().await?;
        zones
            .iter()
            .find(|z| {
                z["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(&zone_key))
            })
            .and_then(|z| z["id"].as_str().map(String::from))
            .ok_or_else(|| ApiErr(StatusCode::NOT_FOUND, format!("zone {zone_key}")))?
    } else {
        zone_key.clone()
    };
    let recs = cf.dns_records(&zone_id).await?;
    audit(&ctx, "cloudflare_dns", &p.name, &zone_key, "ok");
    let slim: Vec<Value> = recs
        .iter()
        .map(|r| json!({ "id": r["id"], "type": r["type"], "name": r["name"], "content": r["content"], "proxied": r["proxied"], "ttl": r["ttl"] }))
        .collect();
    Ok(Json(
        json!({ "ok": true, "zoneId": zone_id, "records": slim }),
    ))
}

// ---------- writes ----------

fn changed(ctx: &Ctx) {
    let _ = tauri::Emitter::emit(&ctx.app, "vault-changed", ());
}

async fn kinds(State(ctx): State<Ctx>, headers: HeaderMap) -> ApiResult {
    auth(&ctx, &headers)?;
    Ok(Json(json!({ "ok": true, "kinds": crate::kinds::all() })))
}

async fn save_item(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Json(req): Json<ItemInput>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let plan = ctx.vault.read(|u| agent_write::plan_item(u, &req))?;
    let action = if plan.create {
        "create_item"
    } else {
        "update_item"
    };
    gate(&ctx, &plan.owner, action, &plan.detail, plan.strict).await?;
    // The user may have edited the vault while the dialog was open: re-plan and require the same diff.
    let again = ctx.vault.read(|u| agent_write::plan_item(u, &req))?;
    if again.detail != plan.detail {
        audit(&ctx, action, &plan.owner.name, &plan.detail, "conflict");
        return Err(ApiErr(
            StatusCode::CONFLICT,
            "dữ liệu đã thay đổi trong lúc chờ duyệt — hãy đọc lại context và thử lại".into(),
        ));
    }
    let saved = ctx.vault.save_item(again.value)?;
    let summary = ctx
        .vault
        .read(|u| Ok(agent_write::item_summary(u, &saved)))?;
    audit(&ctx, action, &plan.owner.name, &plan.detail, "ok");
    changed(&ctx);
    Ok(Json(
        json!({ "ok": true, "created": plan.create, "item": summary }),
    ))
}

#[derive(Deserialize)]
struct DeleteItemReq {
    project: Option<String>,
    item: String,
}

async fn delete_item(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Json(req): Json<DeleteItemReq>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let plan = ctx
        .vault
        .read(|u| agent_write::plan_delete_item(u, req.project.as_deref(), &req.item))?;
    gate(&ctx, &plan.owner, "delete_item", &plan.detail, true).await?;
    ctx.vault.delete_item(&plan.value.id)?;
    audit(&ctx, "delete_item", &plan.owner.name, &plan.detail, "ok");
    changed(&ctx);
    Ok(Json(json!({ "ok": true, "deleted": plan.value.title })))
}

async fn save_project(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Json(req): Json<ProjectInput>,
) -> ApiResult {
    auth(&ctx, &headers)?;
    let plan = ctx.vault.read(|u| agent_write::plan_project(u, &req))?;
    if plan.create {
        // No policy exists yet for a new project: always ask.
        if !ctx
            .approvals
            .request(&ctx.app, &plan.owner, "create_project", &plan.detail, true)
            .await
        {
            audit(
                &ctx,
                "create_project",
                &plan.owner.name,
                &plan.detail,
                "denied",
            );
            return Err(ApiErr(
                StatusCode::FORBIDDEN,
                "người dùng đã từ chối (hoặc hết thời gian chờ duyệt)".into(),
            ));
        }
    } else {
        gate(
            &ctx,
            &plan.owner,
            "update_project",
            &plan.detail,
            plan.strict,
        )
        .await?;
    }
    let again = ctx.vault.read(|u| agent_write::plan_project(u, &req))?;
    if !plan.create && again.detail != plan.detail {
        return Err(ApiErr(
            StatusCode::CONFLICT,
            "dữ liệu đã thay đổi trong lúc chờ duyệt — hãy thử lại".into(),
        ));
    }
    let value = if plan.create { plan.value } else { again.value };
    let saved = ctx.vault.save_project(value)?;
    let action = if plan.create {
        "create_project"
    } else {
        "update_project"
    };
    audit(&ctx, action, &saved.name, &plan.detail, "ok");
    changed(&ctx);
    Ok(Json(json!({
        "ok": true,
        "created": plan.create,
        "project": { "id": saved.id, "name": saved.name, "policy": saved.agent_policy, "repoPath": saved.repo_path },
    })))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{
        identity_env_names, identity_redactions, merge_identity_env, redact_identity_text,
        ssh_identity_detail, ssh_identity_display,
    };

    #[test]
    fn identity_env_validation_accepts_and_deduplicates_names() {
        let names = identity_env_names(&[
            "ACME_SSH_IDENTITY".into(),
            "acme_ssh_identity".into(),
            "DEVHUB_SSH_IDENTITY".into(),
        ])
        .expect("valid identity names");
        assert_eq!(
            names.iter().map(String::as_str).collect::<Vec<_>>(),
            ["DEVHUB_SSH_IDENTITY", "ACME_SSH_IDENTITY"]
        );
    }

    #[test]
    fn ssh_identity_validation_rejects_blank_values() {
        assert!(super::validate_ssh_identity("").is_err());
        assert!(super::validate_ssh_identity("   ").is_err());
        assert!(super::validate_ssh_identity("VPS prod").is_ok());
    }

    #[test]
    fn identity_env_validation_rejects_unsafe_names_and_too_many_names() {
        for name in ["PATH", "NODE_OPTIONS", "1_IDENTITY", "A-B_IDENTITY"] {
            assert!(
                identity_env_names(&[name.into()]).is_err(),
                "accepted {name}"
            );
        }
        let too_long = format!("{}_IDENTITY", "A".repeat(56));
        assert_eq!(too_long.len(), 65);
        assert!(identity_env_names(&[too_long]).is_err());
        let too_many: Vec<String> = (0..9).map(|n| format!("KEY{n}_IDENTITY")).collect();
        assert!(identity_env_names(&too_many).is_err());
        let too_many_including_default: Vec<String> = std::iter::once("DEVHUB_SSH_IDENTITY".into())
            .chain((0..8).map(|n| format!("KEY{n}_IDENTITY")))
            .collect();
        assert!(identity_env_names(&too_many_including_default).is_err());
    }

    #[test]
    fn identity_environment_overrides_project_names_case_insensitively() {
        let names = identity_env_names(&["ACME_SSH_IDENTITY".into()]).expect("names");
        let env = merge_identity_env(
            vec![
                ("devhub_ssh_identity".into(), "project-value".into()),
                ("acme_ssh_identity".into(), "old-value".into()),
                ("OTHER".into(), "kept".into()),
                ("other".into(), "duplicate-case".into()),
            ],
            "C:\\runtime\\keys\\exec-1.key",
            &names,
        );
        assert_eq!(
            env,
            vec![
                ("OTHER".into(), "kept".into()),
                (
                    "DEVHUB_SSH_IDENTITY".into(),
                    "C:\\runtime\\keys\\exec-1.key".into()
                ),
                (
                    "ACME_SSH_IDENTITY".into(),
                    "C:\\runtime\\keys\\exec-1.key".into()
                ),
            ]
        );
    }

    #[test]
    fn approval_and_display_details_include_only_identity_label_and_env_names() {
        let names = identity_env_names(&["ACME_SSH_IDENTITY".into()]).expect("names");
        let key_path = "C:\\runtime\\keys\\exec-private.key";
        let script = format!("pnpm infra:apply {key_path}");
        let redactions = identity_redactions(key_path);
        let detail = redact_identity_text(
            &ssh_identity_detail(Path::new("C:\\repo\\acme"), &script, "VPS Acme", &names),
            &redactions,
        );
        let display = redact_identity_text(
            &ssh_identity_display(&script, "VPS Acme", &names),
            &redactions,
        );
        for text in [&detail, &display] {
            assert!(text.contains("VPS Acme"));
            assert!(text.contains("DEVHUB_SSH_IDENTITY"));
            assert!(text.contains("ACME_SSH_IDENTITY"));
            assert!(!text.contains(key_path));
        }
    }
}
