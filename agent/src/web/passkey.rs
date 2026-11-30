//! Passkeys (WebAuthn): in place of the password for a while, for a device the
//! person here allowed it to, after the password was typed there once. Beside
//! the device's own key, never instead of it: a passkey may be copied to other
//! devices by whoever keeps it, and one passkey serves many computers.
//! Only for PhoLink's page (direct.rs): a passkey belongs to a name.

use base64::Engine;
use serde::{Deserialize, Serialize};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;
/// The name passkeys of the page belong to.
const RP: &str = "voidthrum.github.io";
/// How long it stands in for the password.
pub const DAYS: u64 = 30;
pub const LASTS: u64 = DAYS * 24 * 3600;
const MAX: usize = 4096;

/// What the page has of a passkey: all of it is public.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub id: String,
    /// Uncompressed P-256 point, hex.
    pub key: String,
}

/// A device's way in without the password.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Remembered {
    /// The person here allows it.
    #[serde(default)]
    pub allowed: bool,
    /// The first one after that. Another is refused until they allow it anew.
    #[serde(default)]
    pub key: Option<Key>,
    /// Until then (Unix time).
    #[serde(default)]
    pub until: u64,
}

impl Remembered {
    /// For the page, which knows the device's id.
    pub fn state(&self, unix: u64) -> &'static str {
        match &self.key {
            _ if !self.allowed => "off",
            None => "allowed",
            Some(_) if self.fresh(unix) => "ready",
            Some(_) => "expired",
        }
    }

    /// (Not for longer, either: a clock that was set back.)
    pub fn fresh(&self, unix: u64) -> bool {
        self.allowed && self.until > unix && self.until - unix <= LASTS
    }

    /// The password was typed: from now on, and whether it was taken.
    pub fn renew(&mut self, key: &Key, unix: u64) -> bool {
        let good = self.allowed && good_key(key) && self.key.as_ref().is_none_or(|k| k == key);
        if good {
            self.key = Some(key.clone());
            self.until = unix + LASTS;
        }
        good
    }
}

fn good_key(key: &Key) -> bool {
    let hex = key.key.len() == 130 && key.key.starts_with("04") && key.key.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    hex && !key.id.is_empty() && key.id.len() <= 1400 && key.id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

/// An answer of the browser's: base64url.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Assertion {
    pub client: String,
    pub authenticator: String,
    pub signature: String,
}

#[derive(Deserialize)]
struct Client {
    #[serde(rename = "type")]
    kind: String,
    challenge: String,
    origin: String,
    #[serde(default, rename = "crossOrigin")]
    cross_origin: bool,
    #[serde(default, rename = "topOrigin")]
    top_origin: Option<String>,
}

fn sha256(data: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, data).as_ref().to_vec()
}

/// What it has to have signed: for this computer, this device, this once.
pub fn challenge(origin: &str, cert: &str, device: &str, nonce: &str) -> String {
    B64.encode(sha256(format!("pholink passkey v1\n{origin}\n{cert}\n{device}\n{nonce}").as_bytes()))
}

/// Whether `key` answered `challenge` at `origin`, with the person there
/// verified (finger, face or the screen lock), not only present.
pub fn verify(key: &Key, a: &Assertion, challenge: &str, origin: &str) -> bool {
    if [&a.client, &a.authenticator, &a.signature].iter().any(|part| part.len() > MAX) {
        return false;
    }
    let (Ok(client), Ok(data), Ok(signature)) = (B64.decode(&a.client), B64.decode(&a.authenticator), B64.decode(&a.signature)) else { return false };
    let Ok(said) = serde_json::from_slice::<Client>(&client) else { return false };
    if said.kind != "webauthn.get" || said.challenge != challenge || said.origin != origin || said.cross_origin || said.top_origin.is_some() {
        return false;
    }
    // The name's hash, flags (1: present, 4: verified), a count.
    let (Some(name), Some(flags)) = (data.get(..32), data.get(32)) else { return false };
    if data.len() < 37 || name != sha256(RP.as_bytes()) || flags & 5 != 5 || !good_key(key) {
        return false;
    }
    let point: Option<Vec<u8>> = (0..key.key.len()).step_by(2).map(|i| u8::from_str_radix(key.key.get(i..i + 2)?, 16).ok()).collect();
    let Some(point) = point else { return false };
    let signed = [data, sha256(&client)].concat();
    ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_ASN1, point).verify(&signed, &signature).is_ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};

    pub const ORIGIN: &str = "https://voidthrum.github.io";

    pub struct Phone(EcdsaKeyPair);

    impl Phone {
        pub fn new() -> Self {
            let rng = ring::rand::SystemRandom::new();
            let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
            Self(EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, doc.as_ref(), &rng).unwrap())
        }
        pub fn key(&self) -> Key {
            Key { id: "abc-_1".into(), key: self.0.public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect() }
        }
        pub fn answers_as(&self, client: &str, rp: &str, flags: u8) -> Assertion {
            let data = [sha256(rp.as_bytes()), vec![flags, 0, 0, 0, 0]].concat();
            let signed = [data.clone(), sha256(client.as_bytes())].concat();
            let signature = self.0.sign(&ring::rand::SystemRandom::new(), &signed).unwrap();
            Assertion { client: B64.encode(client), authenticator: B64.encode(data), signature: B64.encode(signature.as_ref()) }
        }
        pub fn answers(&self, challenge: &str) -> Assertion {
            self.answers_as(&client(challenge, ORIGIN, "webauthn.get", ""), RP, 5)
        }
    }

    fn client(challenge: &str, origin: &str, kind: &str, more: &str) -> String {
        format!(r#"{{"type":"{kind}","challenge":"{challenge}","origin":"{origin}","crossOrigin":false{more}}}"#)
    }

    #[test]
    fn only_the_verified_person_at_this_page_answers() {
        let (p, other) = (Phone::new(), Phone::new());
        let c = challenge(ORIGIN, "cert", "device", "nonce");
        let says = |client: String, rp: &str, flags: u8| verify(&p.key(), &p.answers_as(&client, rp, flags), &c, ORIGIN);
        assert!(verify(&p.key(), &p.answers(&c), &c, ORIGIN));
        assert!(says(client(&c, ORIGIN, "webauthn.get", r#","more":1"#), RP, 0x1d), "what is unknown is let be");
        assert!(!verify(&other.key(), &p.answers(&c), &c, ORIGIN));
        // Present, but nobody looked who; nor the other way round.
        assert!(!says(client(&c, ORIGIN, "webauthn.get", ""), RP, 1) && !says(client(&c, ORIGIN, "webauthn.get", ""), RP, 4));
        assert!(!says(client(&c, "https://evil.example", "webauthn.get", ""), RP, 5));
        assert!(!says(client(&c, ORIGIN, "webauthn.create", ""), RP, 5));
        assert!(!says(client(&c, ORIGIN, "webauthn.get", ""), "evil.example", 5));
        assert!(!says(client(&c, ORIGIN, "webauthn.get", r#","topOrigin":"https://evil.example""#), RP, 5));
        assert!(!says(client(&c, ORIGIN, "webauthn.get", "").replace("false", "true"), RP, 5));
        for wrong in [challenge(ORIGIN, "cert2", "device", "nonce"), challenge(ORIGIN, "cert", "device2", "nonce"), challenge(ORIGIN, "cert", "device", "nonce2"), challenge("x", "cert", "device", "nonce")] {
            assert!(!says(client(&wrong, ORIGIN, "webauthn.get", ""), RP, 5));
        }
        // Nonsense of any kind.
        let good = p.answers(&c);
        for bad in ["", "%", "AAAA", &"A".repeat(MAX + 4)] {
            for a in [Assertion { client: bad.into(), ..good.clone() }, Assertion { authenticator: bad.into(), ..good.clone() }, Assertion { signature: bad.into(), ..good.clone() }] {
                assert!(!verify(&p.key(), &a, &c, ORIGIN));
            }
        }
        for key in ["", "04", &"04".repeat(65), &"é".repeat(65)] {
            assert!(!verify(&Key { id: "a".into(), key: key.into() }, &good, &c, ORIGIN));
        }
    }

    #[test]
    fn thirty_days_from_the_password_and_one_key() {
        let (a, b) = (Phone::new().key(), Phone::new().key());
        let mut r = Remembered::default();
        assert!(!r.renew(&a, 1000) && r.state(1000) == "off", "not unless it was allowed here");
        r.allowed = true;
        assert_eq!(r.state(1000), "allowed");
        assert!(r.renew(&a, 1000) && r.state(1000) == "ready" && r.state(1000 + LASTS - 1) == "ready");
        assert_eq!(r.state(1000 + LASTS), "expired");
        assert!(!r.fresh(999), "a clock that was set back");
        assert!(!r.renew(&b, 2000) && r.key.as_ref() == Some(&a) && r.until == 1000 + LASTS, "another one in its place");
        assert!(!r.renew(&Key { id: String::new(), ..a.clone() }, 2000));
        assert!(r.renew(&a, 2000) && r.until == 2000 + LASTS);
        r.allowed = false;
        assert!(!r.fresh(2000) && r.state(2000) == "off", "taken back");
    }
}
