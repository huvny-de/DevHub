//! Master-key derivation (Argon2id) and record sealing (XChaCha20-Poly1305).
//!
//! Every record is sealed independently with a fresh 24-byte random nonce and
//! the record id as associated data, so ciphertexts cannot be swapped between
//! rows without failing authentication.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{AppError, AppResult};

const NONCE_LEN: usize = 24;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KdfParams {
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        // 64 MiB, 3 passes: ~0.3–0.6 s on a desktop CPU.
        Self {
            m_kib: 64 * 1024,
            t: 3,
            p: 1,
        }
    }
}

pub struct MasterKey(Zeroizing<[u8; 32]>);

pub fn random_bytes<const N: usize>() -> AppResult<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|_| AppError::Crypto)?;
    Ok(buf)
}

pub fn random_token() -> AppResult<String> {
    let bytes = random_bytes::<32>()?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn derive_key(password: &str, salt: &[u8], params: &KdfParams) -> AppResult<MasterKey> {
    let p =
        Params::new(params.m_kib, params.t, params.p, Some(32)).map_err(|_| AppError::Crypto)?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, p);
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|_| AppError::Crypto)?;
    Ok(MasterKey(out))
}

impl MasterKey {
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(Key::from_slice(self.0.as_ref()))
    }

    pub fn seal(&self, aad: &[u8], plaintext: &[u8]) -> AppResult<Vec<u8>> {
        let nonce = random_bytes::<NONCE_LEN>()?;
        let ct = self
            .cipher()
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| AppError::Crypto)?;
        let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn open(&self, aad: &[u8], data: &[u8]) -> AppResult<Zeroizing<Vec<u8>>> {
        if data.len() < NONCE_LEN {
            return Err(AppError::Crypto);
        }
        let (nonce, ct) = data.split_at(NONCE_LEN);
        let pt = self
            .cipher()
            .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad })
            .map_err(|_| AppError::Crypto)?;
        Ok(Zeroizing::new(pt))
    }

    pub fn seal_json<T: Serialize>(&self, aad: &str, value: &T) -> AppResult<Vec<u8>> {
        let bytes = Zeroizing::new(serde_json::to_vec(value)?);
        self.seal(aad.as_bytes(), &bytes)
    }

    pub fn open_json<T: for<'de> Deserialize<'de>>(&self, aad: &str, data: &[u8]) -> AppResult<T> {
        let pt = self.open(aad.as_bytes(), data)?;
        Ok(serde_json::from_slice(&pt)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast() -> KdfParams {
        KdfParams {
            m_kib: 256,
            t: 1,
            p: 1,
        }
    }

    #[test]
    fn roundtrip_and_aad_binding() {
        let key = derive_key("pw", b"0123456789abcdef", &fast()).unwrap();
        let sealed = key.seal(b"id-1", b"hello").unwrap();
        assert_eq!(&*key.open(b"id-1", &sealed).unwrap(), b"hello");
        assert!(key.open(b"id-2", &sealed).is_err());
    }

    #[test]
    fn wrong_password_fails() {
        let a = derive_key("pw", b"0123456789abcdef", &fast()).unwrap();
        let b = derive_key("pw2", b"0123456789abcdef", &fast()).unwrap();
        let sealed = a.seal(b"x", b"secret").unwrap();
        assert!(b.open(b"x", &sealed).is_err());
    }
}
