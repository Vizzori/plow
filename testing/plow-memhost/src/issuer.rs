//! A token issuer with a pinned key set, for workload identity tokens and person tokens, and the
//! key pairs a `read_back` run makes.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{pkcs8::EncodePrivateKey, Signer, SigningKey, Verifier, VerifyingKey};
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use rand::rngs::OsRng;
use serde_json::{json, Value};

/// An OIDC-like issuer: an Ed25519 key, published as a JSON Web Key Set.
#[derive(Clone)]
pub struct Issuer {
    pub iss: String,
    key: SigningKey,
    pub kid: String,
}

impl Issuer {
    pub fn new(iss: &str) -> Self {
        let key = SigningKey::generate(&mut OsRng);
        let kid = URL_SAFE_NO_PAD.encode(&key.verifying_key().to_bytes()[..8]);
        Self {
            iss: iss.into(),
            key,
            kid,
        }
    }

    pub fn jwks(&self) -> Value {
        json!({ "keys": [{
            "kty": "OKP", "crv": "Ed25519", "alg": "EdDSA", "use": "sig",
            "kid": self.kid,
            "x": URL_SAFE_NO_PAD.encode(self.key.verifying_key().to_bytes()),
        }]})
    }

    /// Signs `claims` as a JWT with this issuer's key. `iss` is added unless the claims set it.
    pub fn sign(&self, claims: Value) -> String {
        let mut claims = claims;
        if claims.get("iss").is_none() {
            claims["iss"] = json!(self.iss);
        }
        let der = self.key.to_pkcs8_der().expect("pkcs8");
        let enc = EncodingKey::from_ed_der(der.as_bytes());
        let mut header = Header::new(Algorithm::EdDSA);
        header.kid = Some(self.kid.clone());
        jsonwebtoken::encode(&header, &claims, &enc).expect("sign")
    }

    /// Verifies a token against this issuer's key, audience and expiry.
    pub fn verify(&self, token: &str, audience: &str) -> Option<Value> {
        let x = self.key.verifying_key().to_bytes();
        let dec = DecodingKey::from_ed_components(&URL_SAFE_NO_PAD.encode(x)).ok()?;
        let mut v = Validation::new(Algorithm::EdDSA);
        v.set_audience(&[audience]);
        v.set_issuer(&[self.iss.as_str()]);
        jsonwebtoken::decode::<Value>(token, &dec, &v)
            .ok()
            .map(|d| d.claims)
    }
}

/// The key pair a `read_back` run makes and whose public key it publishes.
#[derive(Clone)]
pub struct RunKey {
    key: SigningKey,
}

impl std::fmt::Debug for RunKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RunKey({})", self.public_b64())
    }
}

impl Default for RunKey {
    fn default() -> Self {
        Self::new()
    }
}

impl RunKey {
    pub fn new() -> Self {
        Self {
            key: SigningKey::generate(&mut OsRng),
        }
    }

    pub fn public_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.key.verifying_key().to_bytes())
    }

    /// The one output line that publishes the key with the start value.
    pub fn key_line(&self, start_value: &str) -> String {
        format!(
            "{} {} {}",
            plow_protocol::read_back::KEY_LINE_PREFIX,
            start_value,
            self.public_b64()
        )
    }

    /// The `plow-run-signature` header for one call.
    pub fn sign_call(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        step_ticket: Option<&str>,
        time: i64,
        nonce: &str,
    ) -> String {
        use sha2::Digest;
        let digest = hex(&sha2::Sha256::digest(body));
        let input = plow_protocol::read_back::signing_input(
            method,
            path,
            &digest,
            step_ticket,
            time,
            nonce,
        );
        let sig = self.key.sign(&input);
        plow_protocol::read_back::RunSignature {
            time,
            nonce: nonce.into(),
            signature: URL_SAFE_NO_PAD.encode(sig.to_bytes()),
        }
        .to_header()
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parses a `plow-run-signature` header.
pub fn parse_signature_header(h: &str) -> Option<(i64, String, Vec<u8>)> {
    let mut parts = h.split(';');
    if parts.next()? != "v1" {
        return None;
    }
    let (mut t, mut n, mut s) = (None, None, None);
    for p in parts {
        let (k, v) = p.split_once('=')?;
        match k {
            "t" => t = v.parse().ok(),
            "n" => n = Some(v.to_string()),
            "s" => s = URL_SAFE_NO_PAD.decode(v).ok(),
            _ => return None,
        }
    }
    Some((t?, n?, s?))
}

/// Verifies a run signature by the public key `pub_b64` over the signing input.
pub fn verify_run_signature(pub_b64: &str, input: &[u8], sig: &[u8]) -> bool {
    let Ok(pk) = URL_SAFE_NO_PAD.decode(pub_b64) else {
        return false;
    };
    let Ok(pk) = <[u8; 32]>::try_from(pk.as_slice()) else {
        return false;
    };
    let Ok(vk) = VerifyingKey::from_bytes(&pk) else {
        return false;
    };
    let Ok(sig) = <[u8; 64]>::try_from(sig) else {
        return false;
    };
    vk.verify(input, &ed25519_dalek::Signature::from_bytes(&sig))
        .is_ok()
}
