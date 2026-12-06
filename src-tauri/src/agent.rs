//! Agent-facing logic shared by the HTTP bridge and the UI: project/item
//! resolution, the markdown context document, and human approvals.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::oneshot;

use crate::error::{AppError, AppResult, other};
use crate::model::{AgentPolicy, Item, Project, now_ms};
use crate::vault::Unlocked;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: String,
    pub project_id: String,
    pub project_name: String,
    pub action: String,
    pub detail: String,
    pub secret: bool,
    pub ts: i64,
}

struct Pending {
    req: ApprovalRequest,
    tx: oneshot::Sender<bool>,
}

#[derive(Default)]
pub struct Approvals {
    pending: Mutex<HashMap<String, Pending>>,
    /// project id -> "auto-approve non-secret actions until"
    grants: Mutex<HashMap<String, Instant>>,
}

impl Approvals {
    pub fn list(&self) -> Vec<ApprovalRequest> {
        let mut v: Vec<ApprovalRequest> = self
            .pending
            .lock()
            .map(|m| m.values().map(|p| p.req.clone()).collect())
            .unwrap_or_default();
        v.sort_by_key(|r| r.ts);
        v
    }

    pub fn grants(&self) -> Vec<(String, u64)> {
        let now = Instant::now();
        self.grants
            .lock()
            .map(|g| {
                g.iter()
                    .filter(|(_, until)| **until > now)
                    .map(|(p, until)| (p.clone(), until.duration_since(now).as_secs()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn revoke_grants(&self) {
        if let Ok(mut g) = self.grants.lock() {
            g.clear();
        }
    }

    fn has_grant(&self, project_id: &str) -> bool {
        self.grants
            .lock()
            .map(|g| {
                g.get(project_id)
                    .is_some_and(|until| *until > Instant::now())
            })
            .unwrap_or(false)
    }

    pub fn resolve(&self, id: &str, approved: bool, grant_minutes: u32) -> AppResult<()> {
        let p = self
            .pending
            .lock()
            .map_err(|_| other("lock poisoned"))?
            .remove(id)
            .ok_or_else(|| AppError::NotFound(format!("approval {id}")))?;
        if approved
            && grant_minutes > 0
            && !p.req.secret
            && let Ok(mut g) = self.grants.lock()
        {
            g.insert(
                p.req.project_id.clone(),
                Instant::now() + Duration::from_secs(u64::from(grant_minutes) * 60),
            );
        }
        let _ = p.tx.send(approved);
        Ok(())
    }

    pub fn deny_all(&self) {
        if let Ok(mut m) = self.pending.lock() {
            for (_, p) in m.drain() {
                let _ = p.tx.send(false);
            }
        }
    }

    /// Ask the user. Resolves to `true` only on explicit approval.
    pub async fn request(
        &self,
        app: &AppHandle,
        project: &Project,
        action: &str,
        detail: &str,
        secret: bool,
    ) -> bool {
        if !secret && self.has_grant(&project.id) {
            return true;
        }
        let req = ApprovalRequest {
            id: uuid::Uuid::new_v4().to_string(),
            project_id: project.id.clone(),
            project_name: project.name.clone(),
            action: action.to_string(),
            detail: detail.to_string(),
            secret,
            ts: now_ms(),
        };
        let (tx, rx) = oneshot::channel();
        match self.pending.lock() {
            Ok(mut m) => {
                m.insert(
                    req.id.clone(),
                    Pending {
                        req: req.clone(),
                        tx,
                    },
                );
            }
            Err(_) => return false,
        }
        let _ = app.emit("approval-request", &req);
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
        let approved = matches!(
            tokio::time::timeout(Duration::from_secs(180), rx).await,
            Ok(Ok(true))
        );
        if let Ok(mut m) = self.pending.lock() {
            m.remove(&req.id);
        }
        let _ = app.emit("approval-closed", &req.id);
        approved
    }
}

/// Find a project an agent may see: by id, by name (case-insensitive), or the active one.
pub fn resolve_project<'a>(u: &'a Unlocked, key: Option<&str>) -> AppResult<&'a Project> {
    let key = key.map(str::trim).filter(|k| !k.is_empty());
    let p = match key {
        Some(k) => u
            .projects
            .get(k)
            .or_else(|| u.projects.values().find(|p| p.name.eq_ignore_ascii_case(k)))
            .or_else(|| {
                let lk = k.to_lowercase();
                let mut matches = u
                    .projects
                    .values()
                    .filter(|p| p.name.to_lowercase().contains(&lk));
                match (matches.next(), matches.next()) {
                    (Some(one), None) => Some(one),
                    _ => None,
                }
            }),
        None => u
            .settings
            .active_project_id
            .as_deref()
            .and_then(|id| u.projects.get(id)),
    };
    match p {
        Some(p) if p.agent_policy != AgentPolicy::Off && !p.archived => Ok(p),
        Some(_) | None if key.is_none() => Err(AppError::NotFound(
            "chưa có project active — hãy chọn project trong DevHub hoặc truyền `project`".into(),
        )),
        _ => Err(AppError::NotFound(format!(
            "project '{}'",
            key.unwrap_or_default()
        ))),
    }
}

/// Find an item inside a project by id, title, or (for ssh) host.
pub fn resolve_item<'a>(
    u: &'a Unlocked,
    project: &Project,
    key: &str,
    kind: Option<&str>,
) -> AppResult<&'a Item> {
    let key = key.trim();
    let items: Vec<&Item> = u
        .project_items(&project.id)
        .into_iter()
        .filter(|i| !i.agent_hidden)
        .filter(|i| kind.is_none_or(|k| i.kind == k))
        .collect();
    items
        .iter()
        .find(|i| i.id == key)
        .or_else(|| items.iter().find(|i| i.title.eq_ignore_ascii_case(key)))
        .or_else(|| {
            items
                .iter()
                .find(|i| i.field("host").is_some_and(|h| h.eq_ignore_ascii_case(key)))
        })
        .or_else(|| {
            let lk = key.to_lowercase();
            let mut m = items
                .iter()
                .filter(|i| i.title.to_lowercase().contains(&lk));
            match (m.next(), m.next()) {
                (Some(one), None) => Some(one),
                _ => None,
            }
        })
        .copied()
        .ok_or_else(|| AppError::NotFound(format!("item '{key}' trong project {}", project.name)))
}

fn policy_text(p: AgentPolicy) -> &'static str {
    match p {
        AgentPolicy::Off => "off",
        AgentPolicy::Read => "read — chỉ đọc context, không chạy lệnh",
        AgentPolicy::Ask => {
            "ask — mỗi lệnh / ssh / secret / ghi dữ liệu cần người dùng duyệt trong DevHub"
        }
        AgentPolicy::Auto => {
            "auto — chạy lệnh / ssh / thêm-sửa dữ liệu không cần duyệt; đọc secret, xóa, ghi đè secret vẫn cần duyệt"
        }
        AgentPolicy::Full => {
            "full — toàn quyền: chạy lệnh / ssh / đọc secret / thêm-sửa-xóa dữ liệu đều không cần duyệt"
        }
    }
}

/// Markdown briefing for an agent (no secret values, ever).
pub fn context_markdown(u: &Unlocked, project: &Project) -> String {
    let mut s = String::new();
    s.push_str(&format!("# Project: {}\n\n", project.name));
    if !project.group.is_empty() {
        s.push_str(&format!("- Group: {}\n", project.group));
    }
    if !project.repo_path.is_empty() {
        s.push_str(&format!("- Local repo: `{}`\n", project.repo_path));
    }
    s.push_str(&format!(
        "- Agent policy: {}\n",
        policy_text(project.agent_policy)
    ));
    if !project.description.is_empty() {
        s.push_str(&format!("\n{}\n", project.description));
    }
    if !project.agent_notes.trim().is_empty() {
        s.push_str("\n## Instructions from the owner\n\n");
        s.push_str(project.agent_notes.trim());
        s.push('\n');
    }

    let items: Vec<&Item> = u
        .project_items(&project.id)
        .into_iter()
        .filter(|i| !i.agent_hidden)
        .collect();
    let mut sections: Vec<&str> = items
        .iter()
        .map(|i| {
            if i.section.is_empty() {
                "Khác"
            } else {
                i.section.as_str()
            }
        })
        .collect();
    sections.sort();
    sections.dedup();
    if !items.is_empty() {
        s.push_str("\n## Resources\n");
    }
    for sec in sections {
        s.push_str(&format!("\n### {sec}\n\n"));
        for i in items.iter().filter(|i| {
            (if i.section.is_empty() {
                "Khác"
            } else {
                i.section.as_str()
            }) == sec
        }) {
            let linked = if i.project_id != project.id {
                " (shared)"
            } else {
                ""
            };
            s.push_str(&format!(
                "- **{}** [{}]{} — id `{}`\n",
                i.title, i.kind, linked, i.id
            ));
            let mut secrets = Vec::new();
            for f in &i.fields {
                if f.value.is_empty() {
                    continue;
                }
                if f.secret || crate::kinds::must_be_secret(&i.kind, &f.key) {
                    secrets.push(f.key.as_str());
                } else if f.ftype == "multiline" {
                    s.push_str(&format!(
                        "  - {}:\n```\n{}\n```\n",
                        label(f.key.as_str(), &f.label),
                        f.value
                    ));
                } else {
                    s.push_str(&format!(
                        "  - {}: {}\n",
                        label(f.key.as_str(), &f.label),
                        f.value
                    ));
                }
            }
            if !secrets.is_empty() {
                s.push_str(&format!(
                    "  - secrets stored (fetch with devhub_get_secret{}): {}\n",
                    if project.agent_policy == AgentPolicy::Full {
                        ""
                    } else {
                        ", needs approval"
                    },
                    secrets.join(", ")
                ));
            }
            if i.kind == "ssh" {
                s.push_str(&format!(
                    "  - run remote commands: devhub_ssh_exec target=\"{}\"\n",
                    i.title
                ));
            }
            if !i.notes.trim().is_empty() {
                s.push_str(&format!(
                    "  - notes: {}\n",
                    i.notes.trim().replace('\n', "\n    ")
                ));
            }
        }
    }
    let env: Vec<String> = u
        .project_env(&project.id)
        .into_iter()
        .map(|(k, _)| k)
        .collect();
    s.push_str("\n## Environment injected into devhub_run / devhub_wrangler\n\n");
    s.push_str(&format!(
        "{}\n",
        env.iter()
            .map(|k| format!("`{k}`"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    s.push_str(
        "\nWorking directory for devhub_run is the local repo. Values of these variables are never shown to you; \
         use them by name inside commands (e.g. `npx wrangler deploy` picks up CLOUDFLARE_API_TOKEN automatically).\n",
    );
    s.push_str(
        "\n## Keeping DevHub up to date\n\nWhen you learn about infrastructure that is missing here (a new server, domain, \
         account, API key, env var…), record it with devhub_save_item (devhub_kinds lists field keys). Update an \
         existing item by passing `item` = its id. Put credentials in fields — they are stored encrypted and \
         never shown back to you.\n",
    );
    s
}

fn label<'a>(key: &'a str, label: &'a str) -> &'a str {
    if label.is_empty() { key } else { label }
}
