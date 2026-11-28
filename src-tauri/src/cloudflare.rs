//! Thin Cloudflare v4 API client. Credentials come from a `cloudflare` item.

use reqwest::{Client, Method, RequestBuilder};
use serde_json::{Value, json};

use crate::error::{AppError, AppResult, other};
use crate::model::Item;

const BASE: &str = "https://api.cloudflare.com/client/v4";

pub enum Auth {
    Token(String),
    GlobalKey { email: String, key: String },
}

pub struct Cf {
    client: Client,
    auth: Auth,
    pub account_id: Option<String>,
}

impl Cf {
    pub fn from_item(item: &Item) -> AppResult<Self> {
        let auth = if let Some(t) = item.field("api_token") {
            Auth::Token(t.to_string())
        } else if let (Some(k), Some(e)) = (item.field("api_key"), item.field("email")) {
            Auth::GlobalKey {
                email: e.to_string(),
                key: k.to_string(),
            }
        } else {
            return Err(AppError::Invalid(
                "Item Cloudflare cần api_token (hoặc email + api_key)".into(),
            ));
        };
        let client = Client::builder()
            .user_agent("DevHub/0.1")
            .timeout(std::time::Duration::from_secs(30))
            .build()?;
        Ok(Self {
            client,
            auth,
            account_id: item.field("account_id").map(String::from),
        })
    }

    fn req(&self, method: Method, path: &str) -> RequestBuilder {
        let rb = self.client.request(method, format!("{BASE}{path}"));
        match &self.auth {
            Auth::Token(t) => rb.bearer_auth(t),
            Auth::GlobalKey { email, key } => {
                rb.header("X-Auth-Email", email).header("X-Auth-Key", key)
            }
        }
    }

    async fn send(&self, rb: RequestBuilder) -> AppResult<Value> {
        let resp = rb.send().await?;
        let status = resp.status();
        let body: Value = resp.json().await.unwrap_or(Value::Null);
        if !status.is_success() || body.get("success").and_then(Value::as_bool) == Some(false) {
            let msg = body
                .get("errors")
                .and_then(Value::as_array)
                .map(|errs| {
                    errs.iter()
                        .map(|e| {
                            format!(
                                "{} {}",
                                e.get("code").map(|c| c.to_string()).unwrap_or_default(),
                                e.get("message").and_then(Value::as_str).unwrap_or("")
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                })
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(other(format!("Cloudflare: {msg}")));
        }
        Ok(body)
    }

    /// GET with automatic pagination over `result_info.total_pages`.
    async fn get_all(&self, path: &str, per_page: u32) -> AppResult<Vec<Value>> {
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let sep = if path.contains('?') { '&' } else { '?' };
            let body = self
                .send(self.req(
                    Method::GET,
                    &format!("{path}{sep}page={page}&per_page={per_page}"),
                ))
                .await?;
            if let Some(arr) = body.get("result").and_then(Value::as_array) {
                out.extend(arr.iter().cloned());
            }
            let total = body
                .pointer("/result_info/total_pages")
                .and_then(Value::as_u64)
                .unwrap_or(1) as u32;
            if page >= total || page >= 50 {
                break;
            }
            page += 1;
        }
        Ok(out)
    }

    fn account(&self) -> AppResult<&str> {
        self.account_id
            .as_deref()
            .ok_or_else(|| AppError::Invalid("Item Cloudflare thiếu account_id".into()))
    }

    pub async fn verify(&self) -> AppResult<Value> {
        match &self.auth {
            Auth::Token(_) => {
                // User-owned tokens verify here; account-owned tokens via the account endpoint.
                match self
                    .send(self.req(Method::GET, "/user/tokens/verify"))
                    .await
                {
                    Ok(v) => Ok(v.get("result").cloned().unwrap_or(Value::Null)),
                    Err(e) => match &self.account_id {
                        Some(acc) => Ok(self
                            .send(self.req(Method::GET, &format!("/accounts/{acc}/tokens/verify")))
                            .await?
                            .get("result")
                            .cloned()
                            .unwrap_or(Value::Null)),
                        None => Err(e),
                    },
                }
            }
            Auth::GlobalKey { .. } => Ok(self
                .send(self.req(Method::GET, "/user"))
                .await?
                .get("result")
                .cloned()
                .unwrap_or(Value::Null)),
        }
    }

    pub async fn accounts(&self) -> AppResult<Vec<Value>> {
        self.get_all("/accounts", 50).await
    }

    pub async fn zones(&self) -> AppResult<Vec<Value>> {
        self.get_all("/zones", 50).await
    }

    pub async fn dns_records(&self, zone: &str) -> AppResult<Vec<Value>> {
        self.get_all(&format!("/zones/{}/dns_records", enc(zone)), 500)
            .await
    }

    pub async fn save_dns(&self, zone: &str, record: &Value) -> AppResult<Value> {
        let mut body = json!({
            "type": record.get("type").cloned().unwrap_or(json!("A")),
            "name": record.get("name").cloned().unwrap_or(Value::Null),
            "content": record.get("content").cloned().unwrap_or(Value::Null),
            "ttl": record.get("ttl").cloned().unwrap_or(json!(1)),
        });
        if let Some(p) = record.get("proxied") {
            body["proxied"] = p.clone();
        }
        if let Some(p) = record.get("priority").filter(|p| !p.is_null()) {
            body["priority"] = p.clone();
        }
        if let Some(c) = record.get("comment").filter(|c| !c.is_null()) {
            body["comment"] = c.clone();
        }
        let id = record
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let rb = match id {
            Some(id) => self.req(
                Method::PUT,
                &format!("/zones/{}/dns_records/{}", enc(zone), enc(id)),
            ),
            None => self.req(Method::POST, &format!("/zones/{}/dns_records", enc(zone))),
        };
        Ok(self
            .send(rb.json(&body))
            .await?
            .get("result")
            .cloned()
            .unwrap_or(Value::Null))
    }

    pub async fn delete_dns(&self, zone: &str, id: &str) -> AppResult<()> {
        self.send(self.req(
            Method::DELETE,
            &format!("/zones/{}/dns_records/{}", enc(zone), enc(id)),
        ))
        .await?;
        Ok(())
    }

    pub async fn purge_all(&self, zone: &str) -> AppResult<()> {
        self.send(
            self.req(Method::POST, &format!("/zones/{}/purge_cache", enc(zone)))
                .json(&json!({ "purge_everything": true })),
        )
        .await?;
        Ok(())
    }

    pub async fn workers(&self) -> AppResult<Vec<Value>> {
        let acc = self.account()?;
        let body = self
            .send(self.req(
                Method::GET,
                &format!("/accounts/{}/workers/scripts", enc(acc)),
            ))
            .await?;
        Ok(body
            .get("result")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    pub async fn pages(&self) -> AppResult<Vec<Value>> {
        let acc = self.account()?;
        let body = self
            .send(self.req(
                Method::GET,
                &format!("/accounts/{}/pages/projects", enc(acc)),
            ))
            .await?;
        Ok(body
            .get("result")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }
}

/// Cloudflare ids are hex; reject anything that could alter the path.
fn enc(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect()
}
