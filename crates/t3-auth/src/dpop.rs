//! DPoP (RFC 9449) proof-of-possession keys and proofs, matching T3's
//! `packages/shared/src/dpop*.ts`: ES256 over P-256, JOSE `r||s` signatures,
//! RFC 7638 thumbprints, `htu` without query/fragment.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::AuthError;

pub struct DpopKey {
    sk: SigningKey,
    x: String,
    y: String,
    thumbprint: String,
}

impl std::fmt::Debug for DpopKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DpopKey").field("thumbprint", &self.thumbprint).finish_non_exhaustive()
    }
}

/// `base64url(sha256(input))`, used for `ath` and thumbprints.
pub fn sha256_b64(input: &[u8]) -> String {
    B64.encode(Sha256::digest(input))
}

impl DpopKey {
    pub fn generate() -> Self {
        Self::from_signing_key(SigningKey::random(&mut rand_core::OsRng))
    }

    /// Restore from [`Self::secret_b64`].
    pub fn from_secret_b64(s: &str) -> Result<Self, AuthError> {
        let bytes = B64
            .decode(s.trim())
            .map_err(|e| AuthError::Storage(format!("bad DPoP key encoding: {e}")))?;
        let sk = SigningKey::from_slice(&bytes)
            .map_err(|e| AuthError::Storage(format!("bad DPoP key: {e}")))?;
        Ok(Self::from_signing_key(sk))
    }

    /// The private scalar, base64url. Treat as a secret.
    pub fn secret_b64(&self) -> String {
        B64.encode(self.sk.to_bytes())
    }

    fn from_signing_key(sk: SigningKey) -> Self {
        let point = sk.verifying_key().to_encoded_point(false);
        let x = B64.encode(point.x().expect("uncompressed point has x"));
        let y = B64.encode(point.y().expect("uncompressed point has y"));
        // RFC 7638: required members in lexicographic order, no whitespace.
        let canonical = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
        let thumbprint = sha256_b64(canonical.as_bytes());
        Self { sk, x, y, thumbprint }
    }

    pub fn thumbprint(&self) -> &str {
        &self.thumbprint
    }

    /// Build a fresh proof. `url` is normalized (query and fragment dropped);
    /// `access_token` adds the `ath` claim.
    pub fn proof(&self, method: &str, url: &str, access_token: Option<&str>) -> String {
        let header = json!({
            "typ": "dpop+jwt",
            "alg": "ES256",
            "jwk": { "kty": "EC", "crv": "P-256", "x": self.x, "y": self.y },
        });
        let mut payload = json!({
            "htm": method.to_ascii_uppercase(),
            "htu": normalize_htu(url),
            "jti": uuid::Uuid::new_v4().to_string(),
            "iat": unix_now(),
        });
        if let Some(t) = access_token {
            payload["ath"] = sha256_b64(t.as_bytes()).into();
        }
        let signing_input = format!(
            "{}.{}",
            B64.encode(header.to_string()),
            B64.encode(payload.to_string())
        );
        let sig: Signature = self.sk.sign(signing_input.as_bytes());
        let sig = sig.normalize_s().unwrap_or(sig);
        format!("{signing_input}.{}", B64.encode(sig.to_bytes()))
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Strip query and fragment; `ws(s)` becomes `http(s)` like T3's server sees it
/// behind cloudflared.
pub fn normalize_htu(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) => {
            u.set_query(None);
            u.set_fragment(None);
            let scheme = match u.scheme() {
                "wss" => Some("https"),
                "ws" => Some("http"),
                _ => None,
            };
            let mut s = u.to_string();
            if let Some(new) = scheme {
                s = format!("{new}{}", &s[u.scheme().len()..]);
            }
            s
        }
        Err(_) => url.split(['?', '#']).next().unwrap_or(url).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    #[test]
    fn proof_roundtrip() {
        let k = DpopKey::generate();
        let k2 = DpopKey::from_secret_b64(&k.secret_b64()).unwrap();
        assert_eq!(k.thumbprint(), k2.thumbprint());

        let p = k.proof("post", "https://relay.example/v1/x?a=1#f", Some("tok"));
        let parts: Vec<&str> = p.split('.').collect();
        assert_eq!(parts.len(), 3);
        let payload: serde_json::Value = serde_json::from_slice(&B64.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(payload["htm"], "POST");
        assert_eq!(payload["htu"], "https://relay.example/v1/x");
        assert_eq!(payload["ath"], sha256_b64(b"tok"));

        let sig = Signature::from_slice(&B64.decode(parts[2]).unwrap()).unwrap();
        let vk = VerifyingKey::from(&k.sk);
        vk.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig).unwrap();
        assert!(sig.normalize_s().is_none(), "signature must be low-S");
    }

    #[test]
    fn htu() {
        assert_eq!(normalize_htu("wss://h.example/ws?t=1"), "https://h.example/ws");
    }
}
