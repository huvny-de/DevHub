//! RFC 6238 TOTP (SHA-1, 6 digits, 30 s) from a base32 secret or otpauth:// URI.

use hmac::{Hmac, Mac};
use serde::Serialize;
use sha1::Sha1;

use crate::error::{AppError, AppResult};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpCode {
    pub code: String,
    pub remaining: u64,
    pub period: u64,
}

fn parse_secret(input: &str) -> AppResult<(Vec<u8>, u64, u32)> {
    let mut secret = input.trim().to_string();
    let mut period = 30u64;
    let mut digits = 6u32;
    if let Some(rest) = secret.strip_prefix("otpauth://") {
        let query = rest.split_once('?').map(|(_, q)| q).unwrap_or("");
        let mut found = None;
        for pair in query.split('&') {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            match k.to_ascii_lowercase().as_str() {
                "secret" => found = Some(v.to_string()),
                "period" => period = v.parse().unwrap_or(30),
                "digits" => digits = v.parse().unwrap_or(6),
                _ => {}
            }
        }
        secret = found.ok_or_else(|| AppError::Invalid("otpauth URI thiếu secret".into()))?;
    }
    let cleaned: String = secret
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let bytes = data_encoding::BASE32_NOPAD
        .decode(cleaned.as_bytes())
        .map_err(|_| AppError::Invalid("TOTP secret không phải base32 hợp lệ".into()))?;
    if !(6..=8).contains(&digits) || period == 0 {
        return Err(AppError::Invalid("tham số TOTP không hợp lệ".into()));
    }
    Ok((bytes, period, digits))
}

pub fn generate(secret: &str, unix_secs: u64) -> AppResult<TotpCode> {
    let (key, period, digits) = parse_secret(secret)?;
    let counter = unix_secs / period;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).map_err(|_| AppError::Crypto)?;
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let bin = ((u32::from(hash[offset]) & 0x7f) << 24)
        | (u32::from(hash[offset + 1]) << 16)
        | (u32::from(hash[offset + 2]) << 8)
        | u32::from(hash[offset + 3]);
    let code = bin % 10u32.pow(digits);
    Ok(TotpCode {
        code: format!("{:0width$}", code, width = digits as usize),
        remaining: period - (unix_secs % period),
        period,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6238_vector() {
        // RFC 6238 SHA-1 test key "12345678901234567890" in base32.
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        // T = 59 -> 94287082 (8 digits) -> last 6 digits 287082.
        assert_eq!(generate(secret, 59).unwrap().code, "287082");
        let uri = format!("otpauth://totp/x?secret={secret}&digits=8");
        assert_eq!(generate(&uri, 59).unwrap().code, "94287082");
    }
}
