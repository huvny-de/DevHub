//! Domain expiry (RDAP), TLS certificate expiry and HTTP health checks.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde_json::Value;
use tokio::net::TcpStream;

use crate::error::{AppResult, other};
use crate::model::{CheckResult, Item, now_ms};

/// Accepts any certificate: we only read its validity window, we never send data.
#[derive(Debug)]
struct InspectOnly(Arc<rustls::crypto::CryptoProvider>);

impl ServerCertVerifier for InspectOnly {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub struct SslInfo {
    pub not_after_ms: i64,
    pub issuer: String,
}

pub async fn check_ssl(host: &str, port: u16) -> AppResult<SslInfo> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| other(format!("TLS config: {e}")))?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(InspectOnly(provider)))
        .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let name = ServerName::try_from(host.to_string())
        .map_err(|_| other(format!("hostname không hợp lệ: {host}")))?;
    let tcp = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect((host, port)))
        .await
        .map_err(|_| other("TLS: hết thời gian kết nối"))?
        .map_err(|e| other(format!("TLS: {e}")))?;
    let tls = tokio::time::timeout(Duration::from_secs(10), connector.connect(name, tcp))
        .await
        .map_err(|_| other("TLS: hết thời gian handshake"))?
        .map_err(|e| other(format!("TLS: {e}")))?;
    let (_, conn) = tls.get_ref();
    let cert = conn
        .peer_certificates()
        .and_then(|c| c.first())
        .ok_or_else(|| other("TLS: server không gửi certificate"))?;
    let (_, parsed) = x509_parser::parse_x509_certificate(cert.as_ref())
        .map_err(|e| other(format!("TLS: cert lỗi: {e}")))?;
    Ok(SslInfo {
        not_after_ms: parsed.validity().not_after.timestamp() * 1000,
        issuer: parsed.issuer().to_string(),
    })
}

pub struct DomainInfo {
    pub expires_ms: Option<i64>,
    pub registrar: Option<String>,
}

pub async fn check_rdap(client: &reqwest::Client, domain: &str) -> AppResult<DomainInfo> {
    let resp = client
        .get(format!("https://rdap.org/domain/{domain}"))
        .header("Accept", "application/rdap+json")
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(other(format!(
            "RDAP không hỗ trợ / không tìm thấy ({})",
            resp.status()
        )));
    }
    let body: Value = resp.json().await?;
    let expires_ms = body
        .get("events")
        .and_then(Value::as_array)
        .and_then(|evs| {
            evs.iter()
                .find(|e| e.get("eventAction").and_then(Value::as_str) == Some("expiration"))
        })
        .and_then(|e| e.get("eventDate").and_then(Value::as_str))
        .and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
        .map(|d| d.timestamp_millis());
    let registrar = body
        .get("entities")
        .and_then(Value::as_array)
        .and_then(|ents| {
            ents.iter()
                .find(|e| {
                    e.get("roles")
                        .and_then(Value::as_array)
                        .is_some_and(|r| r.iter().any(|x| x.as_str() == Some("registrar")))
                })
                .and_then(|e| e.pointer("/vcardArray/1"))
                .and_then(Value::as_array)
                .and_then(|props| {
                    props
                        .iter()
                        .find(|p| p.get(0).and_then(Value::as_str) == Some("fn"))
                })
                .and_then(|p| p.get(3).and_then(Value::as_str))
                .map(String::from)
        });
    Ok(DomainInfo {
        expires_ms,
        registrar,
    })
}

pub async fn check_http(client: &reqwest::Client, url: &str) -> AppResult<(u16, u64)> {
    let start = Instant::now();
    let resp = client.get(url).send().await?;
    Ok((resp.status().as_u16(), start.elapsed().as_millis() as u64))
}

fn host_of(url: &str) -> Option<(String, bool)> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?.split('@').next_back()?;
    let host = host.split(':').next()?.to_string();
    if host.is_empty() {
        return None;
    }
    Some((host, scheme.eq_ignore_ascii_case("https")))
}

pub fn http_client() -> AppResult<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent("DevHub/0.1 (+health-check)")
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// Whether this item has anything worth checking.
pub fn is_checkable(item: &Item) -> bool {
    item.field("domain").is_some()
        || item.field("url").is_some_and(|u| u.starts_with("http"))
        || item.field("health_url").is_some()
}

pub async fn check_item(item: &Item) -> CheckResult {
    let mut r = CheckResult {
        item_id: item.id.clone(),
        checked_at: now_ms(),
        ..Default::default()
    };
    let client = match http_client() {
        Ok(c) => c,
        Err(e) => {
            r.errors.push(e.to_string());
            return r;
        }
    };
    if let Some(domain) = item.field("domain") {
        let domain = domain.trim_start_matches("*.").to_lowercase();
        match check_rdap(&client, &domain).await {
            Ok(info) => {
                r.domain_expires_at = info.expires_ms;
                r.registrar = info.registrar;
            }
            Err(e) => r.errors.push(format!("Domain: {e}")),
        }
        match check_ssl(&domain, 443).await {
            Ok(s) => {
                r.ssl_expires_at = Some(s.not_after_ms);
                r.ssl_issuer = Some(s.issuer);
            }
            Err(e) => r.errors.push(format!("SSL: {e}")),
        }
    }
    let url = item
        .field("health_url")
        .or_else(|| item.field("url").filter(|u| u.starts_with("http")));
    if let Some(url) = url {
        match check_http(&client, url).await {
            Ok((status, ms)) => {
                r.http_status = Some(status);
                r.latency_ms = Some(ms);
            }
            Err(e) => r.errors.push(format!("HTTP: {e}")),
        }
        if r.ssl_expires_at.is_none()
            && let Some((host, true)) = host_of(url)
        {
            match check_ssl(&host, 443).await {
                Ok(s) => {
                    r.ssl_expires_at = Some(s.not_after_ms);
                    r.ssl_issuer = Some(s.issuer);
                }
                Err(e) => r.errors.push(format!("SSL: {e}")),
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::host_of;

    #[test]
    fn parses_host() {
        assert_eq!(
            host_of("https://a.b.com:8443/x?y"),
            Some(("a.b.com".into(), true))
        );
        assert_eq!(host_of("http://u:p@h.io/"), Some(("h.io".into(), false)));
        assert_eq!(host_of("nope"), None);
    }
}
