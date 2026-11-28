//! Google Drive access for encrypted sync.
//!
//! OAuth 2.0 "installed app" flow (loopback redirect + PKCE) with the
//! `drive.appdata` scope: DevHub can only see its own hidden app folder, never
//! the user's files. The sync file stored there is already sealed by the vault.

use std::time::Duration;

use data_encoding::BASE64URL_NOPAD;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::crypto;
use crate::error::{AppError, AppResult, other};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const SCOPE: &str = "https://www.googleapis.com/auth/drive.appdata";
const FILES_URL: &str = "https://www.googleapis.com/drive/v3/files";
const UPLOAD_URL: &str = "https://www.googleapis.com/upload/drive/v3/files";
const ABOUT_URL: &str = "https://www.googleapis.com/drive/v3/about";

#[derive(Clone)]
pub struct OAuthClient {
    pub client_id: String,
    pub client_secret: String,
}

pub struct Tokens {
    pub refresh_token: String,
    pub access_token: String,
    pub expires_in: u64,
}

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveFile {
    pub id: String,
    pub name: String,
}

fn http() -> AppResult<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent(concat!("DevHub/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

async fn check(resp: reqwest::Response, what: &str) -> AppResult<reqwest::Response> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| {
            v["error_description"]
                .as_str()
                .or_else(|| v["error"]["message"].as_str())
                .or_else(|| v["error"].as_str())
                .map(String::from)
        })
        .unwrap_or_else(|| body.chars().take(300).collect());
    if msg.contains("invalid_grant") || msg.contains("expired or revoked") {
        return Err(AppError::Denied(
            "Google Drive: phiên đăng nhập đã hết hạn — hãy kết nối lại".into(),
        ));
    }
    Err(other(format!("Google Drive {what}: HTTP {status} — {msg}")))
}

/// Run the browser consent flow. `open` must open the URL in the user's browser.
pub async fn authorize(
    client: &OAuthClient,
    open: impl FnOnce(&str) -> AppResult<()>,
) -> AppResult<Tokens> {
    if client.client_id.trim().is_empty() {
        return Err(AppError::Invalid("thiếu OAuth Client ID".into()));
    }
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = BASE64URL_NOPAD.encode(&crypto::random_bytes::<32>()?);
    let challenge = BASE64URL_NOPAD.encode(&Sha256::digest(verifier.as_bytes()));
    let state = crypto::random_token()?;
    let url = reqwest::Url::parse_with_params(
        AUTH_URL,
        &[
            ("client_id", client.client_id.trim()),
            ("redirect_uri", redirect.as_str()),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("state", state.as_str()),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ],
    )
    .map_err(|e| other(e.to_string()))?;
    open(url.as_str())?;

    let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(&listener, &state))
        .await
        .map_err(|_| other("hết thời gian chờ đăng nhập Google (5 phút)"))??;

    let resp = http()?
        .post(TOKEN_URL)
        .form(&[
            ("code", code.as_str()),
            ("client_id", client.client_id.trim()),
            ("client_secret", client.client_secret.trim()),
            ("redirect_uri", redirect.as_str()),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await?;
    let tok: TokenResp = check(resp, "token").await?.json().await?;
    let refresh_token = tok
        .refresh_token
        .ok_or_else(|| other("Google không trả về refresh token — thử gỡ quyền DevHub trong tài khoản Google rồi kết nối lại"))?;
    Ok(Tokens {
        refresh_token,
        access_token: tok.access_token,
        expires_in: tok.expires_in.unwrap_or(3600),
    })
}

/// Accept loopback connections until one carries `?code=…&state=…`.
async fn wait_for_code(listener: &tokio::net::TcpListener, state: &str) -> AppResult<String> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = tokio::time::timeout(Duration::from_secs(10), sock.read(&mut buf))
            .await
            .unwrap_or(Ok(0))
            .unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let target = req
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/");
        let parsed = reqwest::Url::parse(&format!("http://127.0.0.1{target}")).ok();
        let get = |k: &str| {
            parsed.as_ref().and_then(|u| {
                u.query_pairs()
                    .find(|(key, _)| key == k)
                    .map(|(_, v)| v.into_owned())
            })
        };
        let (code, err, got_state) = (get("code"), get("error"), get("state"));
        if code.is_none() && err.is_none() {
            // favicon.ico and friends
            let _ = sock
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        let ok = code.is_some() && got_state.as_deref() == Some(state);
        let body = if ok {
            "<h2>DevHub đã kết nối Google Drive.</h2><p>Bạn có thể đóng tab này và quay lại DevHub.</p>"
        } else {
            "<h2>Kết nối Google Drive thất bại.</h2><p>Quay lại DevHub để thử lại.</p>"
        };
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>DevHub</title><body style=\"font-family:system-ui;padding:40px\">{body}</body>"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
            html.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        if let Some(e) = err {
            return Err(AppError::Denied(format!("Google từ chối: {e}")));
        }
        if !ok {
            return Err(AppError::Denied("OAuth state không khớp".into()));
        }
        return code.ok_or_else(|| other("thiếu code"));
    }
}

pub async fn refresh(client: &OAuthClient, refresh_token: &str) -> AppResult<(String, u64)> {
    let resp = http()?
        .post(TOKEN_URL)
        .form(&[
            ("client_id", client.client_id.trim()),
            ("client_secret", client.client_secret.trim()),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ])
        .send()
        .await?;
    let tok: TokenResp = check(resp, "refresh token").await?.json().await?;
    Ok((tok.access_token, tok.expires_in.unwrap_or(3600)))
}

pub async fn account_email(token: &str) -> AppResult<String> {
    let resp = http()?
        .get(ABOUT_URL)
        .query(&[("fields", "user(emailAddress)")])
        .bearer_auth(token)
        .send()
        .await?;
    let v: Value = check(resp, "about").await?.json().await?;
    Ok(v["user"]["emailAddress"]
        .as_str()
        .unwrap_or_default()
        .to_string())
}

/// Files in the app folder whose name starts with `prefix`, newest first.
pub async fn list(token: &str, prefix: &str) -> AppResult<Vec<DriveFile>> {
    let q = format!(
        "name contains '{}' and trashed = false",
        prefix.replace('\'', "")
    );
    let resp = http()?
        .get(FILES_URL)
        .query(&[
            ("spaces", "appDataFolder"),
            ("q", q.as_str()),
            ("fields", "files(id,name)"),
            ("orderBy", "modifiedTime desc"),
            ("pageSize", "50"),
        ])
        .bearer_auth(token)
        .send()
        .await?;
    #[derive(Deserialize)]
    struct ListResp {
        #[serde(default)]
        files: Vec<DriveFile>,
    }
    let r: ListResp = check(resp, "list").await?.json().await?;
    Ok(r.files
        .into_iter()
        .filter(|f| f.name.starts_with(prefix))
        .collect())
}

pub async fn download(token: &str, id: &str) -> AppResult<Vec<u8>> {
    let resp = http()?
        .get(format!("{FILES_URL}/{id}"))
        .query(&[("alt", "media")])
        .bearer_auth(token)
        .send()
        .await?;
    Ok(check(resp, "download").await?.bytes().await?.to_vec())
}

pub async fn upload(token: &str, existing: Option<&str>, name: &str, data: &[u8]) -> AppResult<()> {
    let client = http()?;
    let id = match existing {
        Some(id) => id.to_string(),
        None => {
            let resp = client
                .post(FILES_URL)
                .bearer_auth(token)
                .json(&json!({ "name": name, "parents": ["appDataFolder"], "mimeType": "application/octet-stream" }))
                .send()
                .await?;
            let v: Value = check(resp, "create").await?.json().await?;
            v["id"]
                .as_str()
                .map(String::from)
                .ok_or_else(|| other("Drive không trả về file id"))?
        }
    };
    let resp = client
        .patch(format!("{UPLOAD_URL}/{id}"))
        .query(&[("uploadType", "media")])
        .bearer_auth(token)
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .body(data.to_vec())
        .send()
        .await?;
    check(resp, "upload").await?;
    Ok(())
}

pub async fn delete(token: &str, id: &str) -> AppResult<()> {
    let resp = http()?
        .delete(format!("{FILES_URL}/{id}"))
        .bearer_auth(token)
        .send()
        .await?;
    check(resp, "delete").await?;
    Ok(())
}
