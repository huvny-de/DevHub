//! Item kinds and their standard fields (mirrors `src/lib/kinds.ts`).
//! Used so agent-written items get the same keys, labels and secret flags as
//! items created in the UI, and published to agents through `devhub_kinds`.

use serde::Serialize;

use crate::model::{Field, Item};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldSchema {
    pub key: &'static str,
    pub label: &'static str,
    #[serde(rename = "type")]
    pub ftype: &'static str,
    pub secret: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindSchema {
    pub kind: &'static str,
    pub label: &'static str,
    pub default_section: &'static str,
    pub fields: Vec<FieldSchema>,
    pub hint: &'static str,
}

const fn f(
    key: &'static str,
    label: &'static str,
    ftype: &'static str,
    secret: bool,
) -> FieldSchema {
    FieldSchema {
        key,
        label,
        ftype,
        secret,
    }
}

pub fn all() -> Vec<KindSchema> {
    vec![
        KindSchema {
            kind: "account",
            label: "Tài khoản / Dashboard",
            default_section: "Accounts",
            hint: "Login of a web dashboard or service.",
            fields: vec![
                f("url", "URL đăng nhập", "url", false),
                f("username", "Username", "text", false),
                f("email", "Email", "email", false),
                f("password", "Mật khẩu", "password", true),
                f("totp", "2FA (TOTP secret / otpauth://)", "totp", true),
            ],
        },
        KindSchema {
            kind: "ssh",
            label: "SSH / VPS",
            default_section: "Hosting",
            hint: "Agents can only use key-based SSH (key_path or private_key).",
            fields: vec![
                f("host", "Host / IP", "text", false),
                f("port", "Port", "text", false),
                f("user", "User", "text", false),
                f("key_path", "Đường dẫn private key", "path", false),
                f(
                    "private_key",
                    "Private key (lưu trong vault)",
                    "multiline",
                    true,
                ),
                f("password", "Mật khẩu", "password", true),
                f("jump_host", "Jump host (-J)", "text", false),
                f("provider_url", "Trang quản lý VPS", "url", false),
                f("expires", "Ngày hết hạn", "date", false),
            ],
        },
        KindSchema {
            kind: "domain",
            label: "Domain",
            default_section: "Domain",
            hint: "DevHub checks domain expiry (RDAP) and SSL for the `domain` field.",
            fields: vec![
                f("domain", "Domain", "text", false),
                f("registrar", "Nhà đăng ký", "text", false),
                f("registrar_url", "Trang quản lý domain", "url", false),
                f("expires", "Ngày hết hạn (thủ công)", "date", false),
                f("nameservers", "Nameservers", "text", false),
            ],
        },
        KindSchema {
            kind: "cloudflare",
            label: "Cloudflare",
            default_section: "DevOps",
            hint: "api_token + account_id are injected as CLOUDFLARE_API_TOKEN / CLOUDFLARE_ACCOUNT_ID.",
            fields: vec![
                f("email", "Email tài khoản", "email", false),
                f("account_id", "Account ID", "text", false),
                f("api_token", "API Token", "password", true),
                f(
                    "api_key",
                    "Global API Key (không khuyến nghị)",
                    "password",
                    true,
                ),
                f("url", "Dashboard", "url", false),
            ],
        },
        KindSchema {
            kind: "server",
            label: "Hosting / Server / Service",
            default_section: "Hosting",
            hint: "Hosted service; health_url is checked for uptime.",
            fields: vec![
                f("provider", "Nhà cung cấp", "text", false),
                f("url", "URL dịch vụ / dashboard", "url", false),
                f("health_url", "Health check URL", "url", false),
                f("ip", "IP", "text", false),
                f("plan", "Gói", "text", false),
                f("username", "Username", "text", false),
                f("password", "Mật khẩu", "password", true),
                f("expires", "Ngày hết hạn", "date", false),
            ],
        },
        KindSchema {
            kind: "database",
            label: "Database",
            default_section: "Database",
            hint: "",
            fields: vec![
                f("engine", "Engine", "text", false),
                f("host", "Host", "text", false),
                f("port", "Port", "text", false),
                f("database", "Database", "text", false),
                f("user", "User", "text", false),
                f("password", "Mật khẩu", "password", true),
                f("connection_url", "Connection URL", "password", true),
                f("url", "Console", "url", false),
            ],
        },
        KindSchema {
            kind: "apikey",
            label: "API key / Token",
            default_section: "Backend",
            hint: "",
            fields: vec![
                f("service", "Dịch vụ", "text", false),
                f("key", "Key / Token", "password", true),
                f("url", "Trang quản lý key", "url", false),
                f("expires", "Ngày hết hạn", "date", false),
            ],
        },
        KindSchema {
            kind: "env",
            label: "Biến môi trường",
            default_section: "DevOps",
            hint: "Each field is one variable: key = UPPER_SNAKE name. Mark tokens/passwords secret. Injected into runs.",
            fields: vec![],
        },
        KindSchema {
            kind: "command",
            label: "Lệnh / Script",
            default_section: "DevOps",
            hint: "PowerShell command run in the repo with the project env.",
            fields: vec![
                f("command", "Lệnh", "multiline", false),
                f("cwd", "Thư mục (tương đối repo)", "path", false),
            ],
        },
        KindSchema {
            kind: "repo",
            label: "Git repo",
            default_section: "Frontend",
            hint: "",
            fields: vec![
                f("url", "Remote URL", "url", false),
                f("path", "Đường dẫn local", "path", false),
                f("branch", "Branch chính", "text", false),
            ],
        },
        KindSchema {
            kind: "link",
            label: "Link",
            default_section: "Khác",
            hint: "",
            fields: vec![f("url", "URL", "url", false)],
        },
        KindSchema {
            kind: "note",
            label: "Ghi chú",
            default_section: "Khác",
            hint: "Free text in `notes`.",
            fields: vec![],
        },
    ]
}

pub fn get(kind: &str) -> Option<KindSchema> {
    all().into_iter().find(|k| k.kind == kind)
}

/// Field names that are secret even when the caller forgets to say so.
pub fn looks_secret(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    [
        "password",
        "passwd",
        "secret",
        "token",
        "private_key",
        "api_key",
        "apikey",
        "credential",
        "totp",
    ]
    .iter()
    .any(|w| k.contains(w))
        || k.ends_with("_key")
        || k == "key"
}

/// Fill label / type / secret from the kind's template (a template secret flag always wins).
pub fn apply_template(kind: &str, field: &mut Field) {
    let schema = get(kind);
    match schema.as_ref().and_then(|s| {
        s.fields
            .iter()
            .find(|t| t.key.eq_ignore_ascii_case(&field.key))
    }) {
        Some(t) => {
            field.key = t.key.to_string();
            if field.label.is_empty() {
                field.label = t.label.to_string();
            }
            if field.ftype.is_empty() {
                field.ftype = t.ftype.to_string();
            }
            field.secret |= t.secret;
        }
        None => {
            field.secret |= looks_secret(&field.key);
            if field.ftype.is_empty() {
                field.ftype = if field.secret {
                    "password".into()
                } else {
                    "text".into()
                };
            }
        }
    }
}

/// A field of `kind` with its template label / type / secret flag.
pub fn field(kind: &str, key: &str, value: &str) -> Field {
    let mut f = Field {
        key: key.to_string(),
        label: String::new(),
        value: value.to_string(),
        secret: false,
        ftype: String::new(),
        has_value: false,
    };
    apply_template(kind, &mut f);
    f
}

/// An unsaved item with no fields (the vault assigns id and timestamps).
pub fn new_item(kind: &str, project_id: &str, title: &str, section: &str) -> Item {
    Item {
        id: String::new(),
        project_id: project_id.to_string(),
        linked_project_ids: Vec::new(),
        kind: kind.to_string(),
        title: title.to_string(),
        section: section.to_string(),
        tags: Vec::new(),
        fields: Vec::new(),
        notes: String::new(),
        agent_hidden: false,
        favorite: false,
        created_at: 0,
        updated_at: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_marks_secrets() {
        let mut fld = Field {
            key: "API_TOKEN".into(),
            label: String::new(),
            value: "x".into(),
            secret: false,
            ftype: String::new(),
            has_value: false,
        };
        apply_template("cloudflare", &mut fld);
        assert_eq!(fld.key, "api_token");
        assert!(fld.secret);
        let mut env = Field {
            key: "DATABASE_PASSWORD".into(),
            ..fld.clone()
        };
        env.secret = false;
        apply_template("env", &mut env);
        assert!(env.secret);
        let mut plain = Field {
            key: "NODE_ENV".into(),
            ..fld
        };
        plain.secret = false;
        apply_template("env", &mut plain);
        assert!(!plain.secret);
    }
}
