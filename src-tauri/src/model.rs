use serde::{Deserialize, Serialize};

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// How far an AI agent (via the local bridge / MCP) may go inside a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AgentPolicy {
    /// Project is invisible to agents.
    Off,
    /// Agents can read non-secret context only.
    Read,
    /// Agents can read; every command / ssh / secret request needs approval in the app.
    #[default]
    Ask,
    /// Agents can run commands and ssh without approval. Secrets still need approval.
    Auto,
    /// Full access: nothing in this project needs approval — commands, ssh,
    /// reading secrets, overwriting / deleting data. Items marked hidden stay hidden.
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub agent_policy: AgentPolicy,
    #[serde(default)]
    pub agent_notes: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub secret: bool,
    /// text | url | email | password | multiline | date | path | totp
    #[serde(default, rename = "type")]
    pub ftype: String,
    /// Only meaningful on masked views sent to the UI.
    #[serde(default)]
    pub has_value: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: String,
    pub project_id: String,
    #[serde(default)]
    pub linked_project_ids: Vec<String>,
    /// account | ssh | domain | cloudflare | server | database | apikey | env | command | link | repo | note
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub fields: Vec<Field>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub agent_hidden: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

impl Item {
    pub fn field(&self, key: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|f| f.key.eq_ignore_ascii_case(key))
            .map(|f| f.value.trim())
            .filter(|v| !v.is_empty())
    }

    pub fn belongs_to(&self, project_id: &str) -> bool {
        self.project_id == project_id || self.linked_project_ids.iter().any(|p| p == project_id)
    }

    /// Copy of the item with secret values removed, for the UI and for agents.
    pub fn masked(&self) -> Item {
        let mut out = self.clone();
        for f in &mut out.fields {
            f.has_value = !f.value.is_empty();
            if f.secret || crate::kinds::must_be_secret(&self.kind, &f.key) {
                f.secret = true;
                f.value = String::new();
            }
        }
        out
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub auto_lock_minutes: u32,
    pub clipboard_clear_seconds: u32,
    pub bridge_enabled: bool,
    pub bridge_port: u16,
    pub active_project_id: Option<String>,
    pub global_shortcut: String,
    /// Keep the window out of screenshots / recordings / screen shares and hide
    /// content while a capture tool runs. Per device, not synced.
    pub screen_guard: bool,
    pub sections: Vec<String>,
    pub groups: Vec<String>,
    pub last_check_at: i64,
    /// When `sections` / `groups` last changed (they are synced across devices).
    pub shared_updated_at: i64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_lock_minutes: 15,
            clipboard_clear_seconds: 30,
            bridge_enabled: true,
            bridge_port: 47821,
            active_project_id: None,
            global_shortcut: "CommandOrControl+Shift+Space".into(),
            screen_guard: true,
            sections: [
                "Frontend", "Backend", "Hosting", "Domain", "DevOps", "Database", "Accounts",
                "Khác",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            groups: vec![],
            last_check_at: 0,
            shared_updated_at: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub item_id: String,
    pub checked_at: i64,
    #[serde(default)]
    pub domain_expires_at: Option<i64>,
    #[serde(default)]
    pub registrar: Option<String>,
    #[serde(default)]
    pub ssl_expires_at: Option<i64>,
    #[serde(default)]
    pub ssl_issuer: Option<String>,
    #[serde(default)]
    pub http_status: Option<u16>,
    #[serde(default)]
    pub latency_ms: Option<u64>,
    #[serde(default)]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub ts: i64,
    /// app | agent
    pub source: String,
    pub action: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub detail: String,
    /// ok | denied | error | approved
    #[serde(default)]
    pub outcome: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub projects: Vec<Project>,
    pub items: Vec<Item>,
    pub settings: Settings,
    pub checks: Vec<CheckResult>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultStatus {
    pub initialized: bool,
    pub unlocked: bool,
    pub data_dir: String,
}

/// Remembers a deletion so it can be propagated by sync.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub id: String,
    /// project | item
    pub kind: String,
    pub deleted_at: i64,
}
