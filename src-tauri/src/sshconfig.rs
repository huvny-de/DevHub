//! Reading OpenSSH client config (`~/.ssh/config`) so its hosts can be imported as
//! DevHub `ssh` items. Only concrete `Host` aliases are offered; wildcard blocks
//! (`Host *`, `Host *.corp`) still contribute defaults the way `ssh` applies them:
//! every matching block in file order, first value wins.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::model::Item;

const MAX_INCLUDE_DEPTH: usize = 8;

/// Options mapped onto item fields; everything else is listed in the notes.
const MAPPED: [&str; 5] = ["hostname", "user", "port", "identityfile", "proxyjump"];

#[derive(Debug, Clone, Default)]
struct Block {
    /// `None` = the global section before the first `Host` (applies to every host).
    /// `Some(vec![])` = a `Match` block, which is never evaluated here.
    patterns: Option<Vec<String>>,
    options: Vec<(String, String, String)>, // (lowercase key, original key, value)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SshHost {
    pub alias: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub key_path: String,
    pub jump_host: String,
    /// Other options as `Key value`, kept in the item's notes.
    pub extra: Vec<String>,
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

pub fn default_path() -> AppResult<PathBuf> {
    home_dir()
        .map(|h| h.join(".ssh").join("config"))
        .ok_or_else(|| AppError::Other("không xác định được thư mục home".into()))
}

/// Parse a config file (following `Include`) into the hosts it defines.
pub fn load(path: &Path) -> AppResult<Vec<SshHost>> {
    let text = std::fs::read_to_string(path)?;
    let home = home_dir().unwrap_or_default();
    let base = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| home.join(".ssh"));
    let mut blocks = vec![Block::default()];
    parse_into(&text, &base, &home, 0, &mut blocks);
    Ok(resolve(&blocks, &home))
}

/// Split `Keyword args`, `Keyword=args` or `Keyword = args`.
fn split_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line
        .find(|c: char| c.is_whitespace() || c == '=')
        .unwrap_or(line.len());
    let key = &line[..end];
    let mut rest = line[end..].trim_start();
    if let Some(r) = rest.strip_prefix('=') {
        rest = r.trim_start();
    }
    if key.is_empty() {
        return None;
    }
    Some((key.to_string(), rest.trim_end().to_string()))
}

/// Whitespace-separated arguments, honouring double quotes.
fn words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

fn parse_into(text: &str, base: &Path, home: &Path, depth: usize, blocks: &mut Vec<Block>) {
    for raw in text.lines() {
        let Some((key, value)) = split_line(raw) else {
            continue;
        };
        let lower = key.to_ascii_lowercase();
        match lower.as_str() {
            "host" => blocks.push(Block {
                patterns: Some(words(&value)),
                options: Vec::new(),
            }),
            "match" => blocks.push(Block {
                patterns: Some(Vec::new()),
                options: Vec::new(),
            }),
            "include" => {
                if depth >= MAX_INCLUDE_DEPTH {
                    continue;
                }
                for pattern in words(&value) {
                    for file in include_files(&pattern, base, home) {
                        if let Ok(t) = std::fs::read_to_string(&file) {
                            parse_into(&t, base, home, depth + 1, blocks);
                        }
                    }
                }
            }
            _ => {
                if let Some(b) = blocks.last_mut() {
                    let v = words(&value).join(" ");
                    b.options.push((lower, key, v));
                }
            }
        }
    }
}

fn include_files(pattern: &str, base: &Path, home: &Path) -> Vec<PathBuf> {
    let p = if let Some(rest) = pattern
        .strip_prefix("~/")
        .or_else(|| pattern.strip_prefix("~\\"))
    {
        home.join(rest)
    } else {
        let pb = PathBuf::from(pattern);
        if pb.is_absolute() { pb } else { base.join(pb) }
    };
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![p];
    }
    let Some(dir) = p.parent() else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|f| {
                    f.is_file()
                        && f.file_name()
                            .is_some_and(|n| glob(&name, &n.to_string_lossy()))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// `ssh_config` pattern match: `*` any run, `?` one char, case-insensitive.
fn glob(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

fn block_matches(patterns: &Option<Vec<String>>, alias: &str) -> bool {
    let Some(list) = patterns else { return true };
    let mut hit = false;
    for pat in list {
        // A pattern list may also be comma separated.
        for one in pat.split(',').filter(|s| !s.is_empty()) {
            if let Some(neg) = one.strip_prefix('!') {
                if glob(neg, alias) {
                    return false;
                }
            } else if glob(one, alias) {
                hit = true;
            }
        }
    }
    hit
}

fn is_concrete(pattern: &str) -> bool {
    !pattern.is_empty() && !pattern.starts_with('!') && !pattern.contains(['*', '?', ','])
}

fn expand(value: &str, alias: &str, user: &str, home: &Path) -> String {
    let home_s = home.to_string_lossy();
    let mut v = if let Some(rest) = value
        .strip_prefix("~/")
        .or_else(|| value.strip_prefix("~\\"))
    {
        format!(
            "{}{}{}",
            home_s,
            std::path::MAIN_SEPARATOR,
            rest.replace('/', std::path::MAIN_SEPARATOR_STR)
        )
    } else {
        value.to_string()
    };
    if v.contains('%') {
        let mut out = String::new();
        let mut it = v.chars();
        while let Some(c) = it.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match it.next() {
                Some('%') => out.push('%'),
                Some('d') => out.push_str(&home_s),
                Some('h') | Some('n') => out.push_str(alias),
                Some('r') => out.push_str(user),
                Some(o) => {
                    out.push('%');
                    out.push(o);
                }
                None => out.push('%'),
            }
        }
        v = out;
    }
    v
}

fn resolve(blocks: &[Block], home: &Path) -> Vec<SshHost> {
    let mut aliases: Vec<String> = Vec::new();
    for b in blocks {
        if let Some(list) = &b.patterns {
            for p in list.iter().filter(|p| is_concrete(p)) {
                if !aliases.iter().any(|a| a.eq_ignore_ascii_case(p)) {
                    aliases.push(p.clone());
                }
            }
        }
    }
    let hosts = aliases
        .into_iter()
        .map(|alias| {
            let mut first: HashMap<String, String> = HashMap::new();
            let mut extra: Vec<String> = Vec::new();
            let mut extra_keys: Vec<String> = Vec::new();
            for b in blocks.iter().filter(|b| block_matches(&b.patterns, &alias)) {
                for (lower, key, value) in &b.options {
                    if MAPPED.contains(&lower.as_str()) {
                        first.entry(lower.clone()).or_insert_with(|| value.clone());
                    } else if !extra_keys.contains(lower) {
                        extra_keys.push(lower.clone());
                        extra.push(format!("{key} {value}"));
                    }
                }
            }
            let get = |k: &str| first.get(k).cloned().unwrap_or_default();
            let user = get("user");
            let host = match first.get("hostname") {
                Some(h) => expand(h, &alias, &user, home),
                None => alias.clone(),
            };
            let key_path = match first.get("identityfile") {
                Some(k) if !k.eq_ignore_ascii_case("none") => expand(k, &alias, &user, home),
                _ => String::new(),
            };
            let jump_host = match first.get("proxyjump") {
                Some(j) if !j.eq_ignore_ascii_case("none") => j.clone(),
                _ => String::new(),
            };
            SshHost {
                alias,
                host,
                port: get("port"),
                user,
                key_path,
                jump_host,
                extra,
            }
        })
        .collect();
    resolve_jumps(hosts)
}

/// `ProxyJump prod` only works where the same config exists, so jump hops that
/// name another alias of this file are rewritten to their real `user@host:port`.
fn resolve_jumps(mut hosts: Vec<SshHost>) -> Vec<SshHost> {
    let table: Vec<(String, String, String, String)> = hosts
        .iter()
        .map(|h| {
            (
                h.alias.to_lowercase(),
                h.host.clone(),
                h.user.clone(),
                h.port.clone(),
            )
        })
        .collect();
    for h in &mut hosts {
        if h.jump_host.is_empty() {
            continue;
        }
        let hops: Vec<String> = h
            .jump_host
            .split(',')
            .map(|hop| {
                let hop = hop.trim();
                let (user, rest) = match hop.split_once('@') {
                    Some((u, r)) => (Some(u), r),
                    None => (None, hop),
                };
                let (name, port) = match rest.rsplit_once(':') {
                    Some((n, p)) if p.chars().all(|c| c.is_ascii_digit()) => (n, Some(p)),
                    _ => (rest, None),
                };
                let Some((_, host, auser, aport)) =
                    table.iter().find(|t| t.0 == name.to_lowercase())
                else {
                    return hop.to_string();
                };
                let user = user.map(str::to_string).unwrap_or_else(|| auser.clone());
                let port = port.map(str::to_string).unwrap_or_else(|| aport.clone());
                let mut out = String::new();
                if !user.is_empty() {
                    out.push_str(&user);
                    out.push('@');
                }
                out.push_str(host);
                if !port.is_empty() && port != "22" {
                    out.push(':');
                    out.push_str(&port);
                }
                out
            })
            .collect();
        h.jump_host = hops.join(",");
    }
    hosts
}

/// An existing `ssh` item that already describes this host (same target, or titled
/// with the alias).
pub fn find_existing<'a>(h: &SshHost, items: impl Iterator<Item = &'a Item>) -> Option<&'a Item> {
    let port = |p: &str| {
        if p.is_empty() {
            "22".to_string()
        } else {
            p.to_string()
        }
    };
    let mut by_title = None;
    for it in items.filter(|i| i.kind == "ssh") {
        let same_target = it
            .field("host")
            .is_some_and(|x| x.eq_ignore_ascii_case(&h.host))
            && it.field("user").unwrap_or("") == h.user
            && port(it.field("port").unwrap_or("")) == port(&h.port);
        if same_target {
            return Some(it);
        }
        if by_title.is_none() && it.title.trim().eq_ignore_ascii_case(&h.alias) {
            by_title = Some(it);
        }
    }
    by_title
}

pub fn notes_for(h: &SshHost) -> String {
    let mut s = format!("Import từ ~/.ssh/config (Host {})", h.alias);
    if !h.extra.is_empty() {
        s.push_str("\nTùy chọn khác:\n");
        for e in &h.extra {
            s.push_str("  ");
            s.push_str(e);
            s.push('\n');
        }
        if h.extra
            .iter()
            .any(|e| e.to_ascii_lowercase().starts_with("proxycommand"))
        {
            s.push_str("Lưu ý: ProxyCommand không được DevHub áp dụng khi mở SSH.\n");
        }
    }
    s.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Vec<SshHost> {
        let home = PathBuf::from("C:\\Users\\me");
        let mut blocks = vec![Block::default()];
        parse_into(text, &home.join(".ssh"), &home, 0, &mut blocks);
        resolve(&blocks, &home)
    }

    #[test]
    fn resolves_hosts_with_defaults() {
        let hosts = parse(
            r#"
# global
ServerAliveInterval 30

Host prod web-1
    HostName 203.0.113.5
    User deploy
    Port=2222
    IdentityFile ~/.ssh/id_prod
    ForwardAgent yes

Host bastion
  Hostname bastion.example.com
  User root

Host db
  HostName %h.internal
  ProxyJump bastion
  IdentityFile "C:\keys\my key"

Host skip.corp
  Port 22

Host *.corp !skip.corp
  User corpuser

Host *
  User fallback
  IdentityFile ~/.ssh/id_ed25519

Match host foo
  User nope
"#,
        );
        let aliases: Vec<_> = hosts.iter().map(|h| h.alias.as_str()).collect();
        assert_eq!(aliases, ["prod", "web-1", "bastion", "db", "skip.corp"]);

        let prod = &hosts[0];
        assert_eq!(prod.host, "203.0.113.5");
        assert_eq!(prod.user, "deploy");
        assert_eq!(prod.port, "2222");
        assert_eq!(
            prod.key_path,
            "C:\\Users\\me\\.ssh/id_prod".replace('/', std::path::MAIN_SEPARATOR_STR)
        );
        assert_eq!(prod.extra, ["ServerAliveInterval 30", "ForwardAgent yes"]);
        assert_eq!(hosts[1].host, "203.0.113.5");

        let bastion = &hosts[2];
        assert_eq!(bastion.user, "root");
        assert!(bastion.key_path.ends_with("id_ed25519"));

        let db = &hosts[3];
        assert_eq!(db.host, "db.internal");
        assert_eq!(db.jump_host, "root@bastion.example.com");
        assert_eq!(db.key_path, "C:\\keys\\my key");
        assert_eq!(db.user, "fallback");

        // Negated pattern: *.corp does not apply, so the catch-all user wins.
        assert_eq!(hosts[4].user, "fallback");
        assert_eq!(hosts[4].host, "skip.corp");
    }

    #[test]
    fn glob_matching() {
        assert!(glob("*.corp", "a.CORP"));
        assert!(glob("web-?", "web-1"));
        assert!(!glob("web-?", "web-10"));
        assert!(glob("*", ""));
        assert!(glob("a*b*c", "axxbyyc"));
        assert!(!glob("a*b*c", "axxbyy"));
    }

    #[test]
    fn identity_none_and_quotes() {
        let hosts = parse("Host x\n  IdentityFile none\n  HostName = 10.0.0.1\n");
        assert_eq!(hosts[0].key_path, "");
        assert_eq!(hosts[0].host, "10.0.0.1");
    }
}
