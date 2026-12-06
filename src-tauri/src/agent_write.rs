//! Agent writes: turn a create / update / delete request into a planned change
//! with a human-readable diff (secret values masked) for the approval dialog.
//!
//! Invariants enforced here, whatever the project policy:
//! - agents never see or create `agent_hidden` items and cannot un-hide them;
//! - an agent can mark a field secret but never un-mark one (that would leak it);
//! - agents cannot change a project's agent policy, pin/archive state, or create
//!   a project with a policy other than `ask`;
//! - overwriting / removing an existing secret, deleting an item and editing
//!   owner instructions are "strict": they always need explicit approval.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::agent::{resolve_item, resolve_project};
use crate::error::{AppError, AppResult};
use crate::kinds;
use crate::model::{AgentPolicy, Field, Item, Project};
use crate::vault::{Unlocked, is_env_name};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldInput {
    pub key: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub secret: Option<bool>,
    #[serde(default, rename = "type")]
    pub ftype: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemInput {
    #[serde(default)]
    pub project: Option<String>,
    /// Existing item (id or title) to update; omit to create.
    #[serde(default)]
    pub item: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub fields: Vec<FieldInput>,
    #[serde(default)]
    pub remove_fields: Vec<String>,
    /// Other projects (names / ids) sharing this item. Replaces the current list.
    #[serde(default)]
    pub link_projects: Option<Vec<String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    /// Existing project (id or name) to update; omit to create a new one.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub repo_path: Option<String>,
    #[serde(default)]
    pub agent_notes: Option<String>,
}

/// A write an agent wants to make.
pub struct Planned<T> {
    pub value: T,
    /// Project whose policy governs the write (the item's owner).
    pub owner: Project,
    pub create: bool,
    pub detail: String,
    /// Needs explicit approval even under `auto` or an active grant (not under `full`).
    pub strict: bool,
}

fn shown(f: &Field, kind: &str) -> String {
    if f.value.is_empty() {
        "(trống)".into()
    } else if f.secret || kinds::must_be_secret(kind, &f.key) {
        "•••••• (bí mật)".into()
    } else {
        let v: String = f.value.chars().take(160).collect();
        if v.len() < f.value.len() {
            format!("{v}…")
        } else {
            v
        }
    }
}

fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn writable(p: &Project) -> AppResult<()> {
    match p.agent_policy {
        AgentPolicy::Ask | AgentPolicy::Auto | AgentPolicy::Full if !p.archived => Ok(()),
        _ => Err(AppError::Denied(format!(
            "project '{}' không cho agent ghi dữ liệu",
            p.name
        ))),
    }
}

fn linked_ids(u: &Unlocked, names: &[String], owner: &str) -> AppResult<Vec<String>> {
    let mut out = Vec::new();
    for n in names.iter().filter(|n| !n.trim().is_empty()) {
        let p = resolve_project(u, Some(n))?;
        writable(p)?;
        if p.id != owner && !out.contains(&p.id) {
            out.push(p.id.clone());
        }
    }
    Ok(out)
}

fn project_names(u: &Unlocked, ids: &[String]) -> String {
    let v: Vec<&str> = ids
        .iter()
        .filter_map(|id| u.projects.get(id).map(|p| p.name.as_str()))
        .collect();
    if v.is_empty() {
        "(không)".into()
    } else {
        v.join(", ")
    }
}

fn new_field(kind: &str, fi: &FieldInput) -> AppResult<Field> {
    let mut f = Field {
        key: fi.key.trim().to_string(),
        label: fi.label.clone().unwrap_or_default(),
        value: fi.value.clone().unwrap_or_default(),
        secret: fi.secret.unwrap_or(false),
        ftype: fi.ftype.clone().unwrap_or_default(),
        has_value: false,
    };
    kinds::apply_template(kind, &mut f);
    if kind == "env" && !is_env_name(&f.key) {
        return Err(AppError::Invalid(format!(
            "'{}' không phải tên biến môi trường hợp lệ",
            f.key
        )));
    }
    Ok(f)
}

pub fn plan_item(u: &Unlocked, req: &ItemInput) -> AppResult<Planned<Item>> {
    let project = resolve_project(u, req.project.as_deref())?;
    match req.item.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        None => plan_create_item(u, project, req),
        Some(key) => plan_update_item(u, project, key, req),
    }
}

fn plan_create_item(u: &Unlocked, project: &Project, req: &ItemInput) -> AppResult<Planned<Item>> {
    let kind = req.kind.as_deref().unwrap_or("").trim();
    let schema = kinds::get(kind).ok_or_else(|| {
        let all: Vec<&str> = kinds::all().iter().map(|k| k.kind).collect();
        AppError::Invalid(format!(
            "kind '{kind}' không hợp lệ — dùng một trong: {}",
            all.join(", ")
        ))
    })?;
    writable(project)?;
    let title = req.title.as_deref().unwrap_or("").trim();
    if title.is_empty() {
        return Err(AppError::Invalid("thiếu title".into()));
    }
    let mut fields: Vec<Field> = Vec::new();
    for fi in req.fields.iter().filter(|f| !f.key.trim().is_empty()) {
        let f = new_field(kind, fi)?;
        fields.retain(|x| !x.key.eq_ignore_ascii_case(&f.key));
        fields.push(f);
    }
    let section = req
        .section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(schema.default_section)
        .to_string();
    let linked = linked_ids(u, req.link_projects.as_deref().unwrap_or(&[]), &project.id)?;

    let mut detail = format!("Tạo mới [{kind}] \"{title}\" · {section}\n");
    for f in &fields {
        detail.push_str(&format!("  + {} = {}\n", f.key, shown(f, kind)));
    }
    if !linked.is_empty() {
        detail.push_str(&format!(
            "  dùng chung với: {}\n",
            project_names(u, &linked)
        ));
    }
    if let Some(n) = req.notes.as_deref().filter(|n| !n.trim().is_empty()) {
        detail.push_str(&format!("  notes: {}\n", clip(n, 300)));
    }
    let item = Item {
        id: String::new(),
        project_id: project.id.clone(),
        linked_project_ids: linked,
        kind: kind.into(),
        title: title.into(),
        section,
        tags: req.tags.clone().unwrap_or_default(),
        fields,
        notes: req.notes.clone().unwrap_or_default(),
        agent_hidden: false,
        favorite: false,
        created_at: 0,
        updated_at: 0,
    };
    Ok(Planned {
        value: item,
        owner: project.clone(),
        create: true,
        detail,
        strict: false,
    })
}

fn plan_update_item(
    u: &Unlocked,
    project: &Project,
    key: &str,
    req: &ItemInput,
) -> AppResult<Planned<Item>> {
    let existing = resolve_item(u, project, key, None)?;
    let owner = u.project(&existing.project_id)?;
    writable(owner)?;
    if let Some(k) = req.kind.as_deref().map(str::trim).filter(|k| !k.is_empty())
        && k != existing.kind
    {
        return Err(AppError::Invalid(format!(
            "không đổi được kind ({} → {k}); hãy tạo item mới",
            existing.kind
        )));
    }
    let mut item = existing.clone();
    let mut lines: Vec<String> = Vec::new();
    let mut strict = false;

    if let Some(t) = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != item.title)
    {
        lines.push(format!("  title: {} → {t}", item.title));
        item.title = t.into();
    }
    if let Some(s) = req
        .section
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != item.section)
    {
        lines.push(format!("  section: {} → {s}", item.section));
        item.section = s.into();
    }
    if let Some(tags) = req.tags.clone().filter(|t| *t != item.tags) {
        lines.push(format!("  tags: {}", tags.join(", ")));
        item.tags = tags;
    }
    if let Some(n) = req.notes.clone().filter(|n| *n != item.notes) {
        lines.push(format!("  notes: {}", clip(&n, 300)));
        item.notes = n;
    }
    for fi in req.fields.iter().filter(|f| !f.key.trim().is_empty()) {
        match item
            .fields
            .iter_mut()
            .find(|f| f.key.eq_ignore_ascii_case(fi.key.trim()))
        {
            Some(f) => {
                let before = shown(f, &item.kind);
                if fi.secret == Some(true) && !f.secret {
                    f.secret = true;
                    lines.push(format!("  ~ {}: đánh dấu bí mật", f.key));
                }
                if let Some(l) = fi.label.clone().filter(|l| *l != f.label) {
                    f.label = l;
                }
                if let Some(v) = fi.value.clone().filter(|v| *v != f.value) {
                    if (f.secret || kinds::must_be_secret(&item.kind, &f.key))
                        && !f.value.is_empty()
                    {
                        strict = true;
                    }
                    f.value = v;
                    lines.push(format!(
                        "  ~ {}: {before} → {}",
                        f.key,
                        shown(f, &item.kind)
                    ));
                }
            }
            None => {
                let f = new_field(&item.kind, fi)?;
                lines.push(format!("  + {} = {}", f.key, shown(&f, &item.kind)));
                item.fields.push(f);
            }
        }
    }
    for k in req
        .remove_fields
        .iter()
        .map(|k| k.trim())
        .filter(|k| !k.is_empty())
    {
        if let Some(pos) = item
            .fields
            .iter()
            .position(|f| f.key.eq_ignore_ascii_case(k))
        {
            let f = item.fields.remove(pos);
            if (f.secret || kinds::must_be_secret(&item.kind, &f.key)) && !f.value.is_empty() {
                strict = true;
            }
            lines.push(format!("  - {} (xóa field)", f.key));
        }
    }
    if let Some(names) = &req.link_projects {
        let ids = linked_ids(u, names, &item.project_id)?;
        if ids != item.linked_project_ids {
            lines.push(format!("  dùng chung với: {}", project_names(u, &ids)));
            item.linked_project_ids = ids;
        }
    }
    if lines.is_empty() {
        return Err(AppError::Invalid("không có thay đổi nào".into()));
    }
    let mut detail = format!(
        "Sửa [{}] \"{}\" (project {})\n{}",
        existing.kind,
        existing.title,
        owner.name,
        lines.join("\n")
    );
    if strict {
        detail.push_str("\n\n⚠ Ghi đè hoặc xóa một giá trị bí mật đang có.");
    }
    Ok(Planned {
        value: item,
        owner: owner.clone(),
        create: false,
        detail,
        strict,
    })
}

pub fn plan_delete_item(
    u: &Unlocked,
    project: Option<&str>,
    key: &str,
) -> AppResult<Planned<Item>> {
    let project = resolve_project(u, project)?;
    let item = resolve_item(u, project, key, None)?;
    let owner = u.project(&item.project_id)?;
    writable(owner)?;
    let secrets = item
        .fields
        .iter()
        .filter(|f| (f.secret || kinds::must_be_secret(&item.kind, &f.key)) && !f.value.is_empty())
        .count();
    let detail = format!(
        "Xóa [{}] \"{}\" khỏi project {}\n  {} field, {} giá trị bí mật — không hoàn tác được",
        item.kind,
        item.title,
        owner.name,
        item.fields.len(),
        secrets
    );
    Ok(Planned {
        value: item.clone(),
        owner: owner.clone(),
        create: false,
        detail,
        strict: true,
    })
}

pub fn plan_project(u: &Unlocked, req: &ProjectInput) -> AppResult<Planned<Project>> {
    let text = |v: &Option<String>| v.as_deref().map(str::trim).map(String::from);
    let Some(key) = req
        .project
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
    else {
        let name = text(&req.name)
            .filter(|n| !n.is_empty())
            .ok_or_else(|| AppError::Invalid("thiếu name".into()))?;
        if u.projects
            .values()
            .any(|p| p.name.eq_ignore_ascii_case(&name))
        {
            return Err(AppError::Invalid(format!(
                "project '{name}' đã tồn tại — truyền `project` để sửa"
            )));
        }
        const COLORS: [&str; 8] = [
            "#6366f1", "#0ea5e9", "#10b981", "#f59e0b", "#ef4444", "#ec4899", "#8b5cf6", "#14b8a6",
        ];
        let p = Project {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.clone(),
            group: text(&req.group).unwrap_or_default(),
            color: COLORS[u.projects.len() % COLORS.len()].into(),
            description: text(&req.description).unwrap_or_default(),
            repo_path: text(&req.repo_path).unwrap_or_default(),
            agent_policy: AgentPolicy::Ask,
            agent_notes: req.agent_notes.clone().unwrap_or_default(),
            pinned: false,
            archived: false,
            created_at: 0,
            updated_at: 0,
        };
        let mut detail = format!("Tạo project mới \"{name}\" (quyền agent: Hỏi trước)\n");
        for (k, v) in [
            ("group", &p.group),
            ("repo", &p.repo_path),
            ("mô tả", &p.description),
            ("hướng dẫn agent", &p.agent_notes),
        ] {
            if !v.is_empty() {
                detail.push_str(&format!("  {k}: {}\n", clip(v, 300)));
            }
        }
        return Ok(Planned {
            owner: p.clone(),
            value: p,
            create: true,
            detail,
            strict: false,
        });
    };

    let cur = resolve_project(u, Some(key))?;
    writable(cur)?;
    let mut p = cur.clone();
    let mut lines = Vec::new();
    let mut strict = false;
    if let Some(n) = text(&req.name).filter(|n| !n.is_empty() && *n != p.name) {
        if u.projects
            .values()
            .any(|o| o.id != p.id && o.name.eq_ignore_ascii_case(&n))
        {
            return Err(AppError::Invalid(format!("project '{n}' đã tồn tại")));
        }
        lines.push(format!("  name: {} → {n}", p.name));
        p.name = n;
    }
    for (label, input, slot) in [
        ("group", &req.group, &mut p.group),
        ("mô tả", &req.description, &mut p.description),
        ("repo", &req.repo_path, &mut p.repo_path),
    ] {
        if let Some(v) = text(input).filter(|v| v != slot) {
            lines.push(format!(
                "  {label}: {} → {v}",
                if slot.is_empty() {
                    "(trống)"
                } else {
                    slot.as_str()
                }
            ));
            *slot = v;
        }
    }
    if let Some(n) = req.agent_notes.clone().filter(|n| *n != p.agent_notes) {
        // Owner instructions steer every future agent session: always ask.
        strict = true;
        lines.push(format!("  hướng dẫn agent:\n{}", clip(&n, 800)));
        p.agent_notes = n;
    }
    if lines.is_empty() {
        return Err(AppError::Invalid("không có thay đổi nào".into()));
    }
    let detail = format!("Sửa project \"{}\"\n{}", cur.name, lines.join("\n"));
    Ok(Planned {
        owner: cur.clone(),
        value: p,
        create: false,
        detail,
        strict,
    })
}

/// What an agent gets back after a write (secret values never included).
pub fn item_summary(u: &Unlocked, item: &Item) -> Value {
    json!({
        "id": item.id,
        "kind": item.kind,
        "title": item.title,
        "section": item.section,
        "project": u.projects.get(&item.project_id).map(|p| p.name.clone()).unwrap_or_default(),
        "sharedWith": item.linked_project_ids.iter().filter_map(|id| u.projects.get(id).map(|p| p.name.clone())).collect::<Vec<_>>(),
        "fields": item.fields.iter().map(|f| json!({
            "key": f.key,
            "secret": f.secret || kinds::must_be_secret(&item.kind, &f.key),
            "hasValue": f.has_value || !f.value.is_empty(),
            "value": if f.secret || kinds::must_be_secret(&item.kind, &f.key) {
                Value::Null
            } else {
                Value::String(f.value.clone())
            },
        })).collect::<Vec<_>>(),
    })
}
