//! Device pairing: `reddttytui pair` shows a short code, the browser enters
//! it, and the account crosses end to end encrypted. Shaped like the OAuth 2.1
//! device authorization grant (RFC 8628): a secret `device_code` for the
//! terminal, a short `user_code` for the human, and polling on both sides.
//!
//! 1. CLI `POST /api/pair/start` -> `device_code`, `user_code` (XXXX-XXXX).
//! 2. Browser enters the code, makes a one-time ECDH P-256 key pair and
//!    `POST /api/pair/claim {user_code, browser_key}` -> `claim_token`.
//! 3. CLI polls `/api/pair/cli-poll`, sees the browser key and a fingerprint
//!    of it (the browser shows the same), the user confirms in the terminal.
//! 4. CLI seals the account to the browser key (ECDH -> HKDF-SHA256 ->
//!    AES-256-GCM) and `POST /api/pair/complete`.
//! 5. Browser polls `/api/pair/browser-poll`, gets the ciphertext once and
//!    decrypts it. The server only ever holds ciphertext, in memory, for at
//!    most ten minutes, and forgets the session as soon as it is delivered.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey};
use aws_lc_rs::digest;
use aws_lc_rs::hkdf;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::pairing::PairedAccount;

/// Associated data, HKDF salt and info prefix. Bump on any format change.
pub const CONTEXT: &[u8] = b"reddttytui-pair-v2";
pub const TTL: Duration = Duration::from_secs(10 * 60);
pub const INTERVAL_SECS: u64 = 2;
const MAX_SESSIONS: usize = 512;
const MAX_CIPHERTEXT: usize = 12 * 1024;
/// RFC 8628's suggestion: consonants only, so codes never spell words and
/// survive being read aloud. 20^8 ≈ 2.6e10 codes.
const CODE_ALPHABET: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    SystemRandom::new()
        .fill(&mut out)
        .expect("system randomness");
    out
}

pub fn new_device_code() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

pub fn new_user_code() -> String {
    let raw = random_bytes::<8>();
    let chars: String = raw
        .iter()
        .map(|b| CODE_ALPHABET[*b as usize % CODE_ALPHABET.len()] as char)
        .collect();
    format!("{}-{}", &chars[..4], &chars[4..])
}

/// Accept any spacing, case and dashes the human typed.
pub fn normalize_user_code(raw: &str) -> Option<String> {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.len() != 8 || !clean.bytes().all(|b| CODE_ALPHABET.contains(&b)) {
        return None;
    }
    Some(format!("{}-{}", &clean[..4], &clean[4..]))
}

/// Short fingerprint of the browser's public key, shown on both screens so
/// the person can tell the right browser claimed the code.
pub fn fingerprint(browser_key: &[u8]) -> String {
    let hash = digest::digest(&digest::SHA256, browser_key);
    let b = hash.as_ref();
    format!("{:02X}{:02X}-{:02X}{:02X}", b[0], b[1], b[2], b[3])
}

fn decode_key(b64: &str) -> Result<Vec<u8>> {
    let key = URL_SAFE_NO_PAD
        .decode(b64.trim())
        .map_err(|_| anyhow!("the browser key is not base64url"))?;
    // Uncompressed P-256 point: 0x04 || X || Y.
    if key.len() != 65 || key[0] != 4 {
        bail!("the browser key is not an uncompressed P-256 point");
    }
    Ok(key)
}

/// What the CLI sends to the browser.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sealed {
    pub cli_key: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn aead_key(shared: &[u8], user_code: &str) -> Result<LessSafeKey> {
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, CONTEXT);
    let prk = salt.extract(shared);
    let info = [CONTEXT, b":", user_code.as_bytes()];
    let okm = prk
        .expand(&info, &AES_256_GCM)
        .map_err(|_| anyhow!("key derivation failed"))?;
    Ok(LessSafeKey::new(UnboundKey::from(okm)))
}

/// Seal `account` to the browser's ECDH public key.
pub fn seal_for(browser_key_b64: &str, user_code: &str, account: &PairedAccount) -> Result<Sealed> {
    let browser_key = decode_key(browser_key_b64)?;
    let rng = SystemRandom::new();
    let mine = EphemeralPrivateKey::generate(&ECDH_P256, &rng)
        .map_err(|_| anyhow!("key generation failed"))?;
    let cli_key = mine
        .compute_public_key()
        .map_err(|_| anyhow!("key generation failed"))?;
    let cli_key = cli_key.as_ref().to_vec();
    let key = agreement::agree_ephemeral(
        mine,
        UnparsedPublicKey::new(&ECDH_P256, browser_key.as_slice()),
        anyhow!("the browser key was refused"),
        |shared| aead_key(shared, user_code),
    )?;
    let nonce_bytes = random_bytes::<12>();
    let mut data = serde_json::to_vec(account)?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce_bytes),
        Aad::from(CONTEXT),
        &mut data,
    )
    .map_err(|_| anyhow!("encryption failed"))?;
    Ok(Sealed {
        cli_key: URL_SAFE_NO_PAD.encode(cli_key),
        nonce: URL_SAFE_NO_PAD.encode(nonce_bytes),
        ciphertext: URL_SAFE_NO_PAD.encode(data),
    })
}

// ---- server-side relay --------------------------------------------------------

#[derive(Debug)]
struct Session {
    user_code: String,
    created: Instant,
    browser_key: Option<String>,
    claim_token: Option<String>,
    sealed: Option<Sealed>,
    denied: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum CliPoll {
    Pending,
    Claimed {
        browser_key: String,
        fingerprint: String,
    },
    Expired,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BrowserPoll {
    Pending,
    Done(Sealed),
    Denied,
    Expired,
}

#[derive(Debug, Clone, Serialize)]
pub struct Started {
    pub device_code: String,
    pub user_code: String,
    pub expires_in: u64,
    pub interval: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Claimed {
    pub claim_token: String,
    pub fingerprint: String,
    pub expires_in: u64,
}

/// In-memory pairing sessions. Nothing is written to disk or logged.
pub struct Relay {
    sessions: Mutex<HashMap<String, Session>>,
    failed_claims: Mutex<(Instant, u32)>,
}

impl Default for Relay {
    fn default() -> Self {
        Relay {
            sessions: Mutex::new(HashMap::new()),
            failed_claims: Mutex::new((Instant::now(), 0)),
        }
    }
}

impl Relay {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Session>> {
        let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, s| s.created.elapsed() < TTL);
        map
    }

    pub fn start(&self) -> Result<Started> {
        let mut map = self.lock();
        if map.len() >= MAX_SESSIONS {
            bail!("too many pairings in progress; try again in a minute");
        }
        let mut user_code = new_user_code();
        while map.values().any(|s| s.user_code == user_code) {
            user_code = new_user_code();
        }
        let device_code = new_device_code();
        map.insert(
            device_code.clone(),
            Session {
                user_code: user_code.clone(),
                created: Instant::now(),
                browser_key: None,
                claim_token: None,
                sealed: None,
                denied: false,
            },
        );
        Ok(Started {
            device_code,
            user_code,
            expires_in: TTL.as_secs(),
            interval: INTERVAL_SECS,
        })
    }

    /// Brute-force brake: wrong codes, summed over every caller, per minute.
    fn note_failed_claim(&self) -> bool {
        let mut slot = self.failed_claims.lock().unwrap_or_else(|e| e.into_inner());
        if slot.0.elapsed() > Duration::from_secs(60) {
            *slot = (Instant::now(), 0);
        }
        slot.1 += 1;
        slot.1 <= 600
    }

    pub fn claim(&self, user_code: &str, browser_key: &str) -> Result<Claimed> {
        let code = normalize_user_code(user_code)
            .ok_or_else(|| anyhow!("invalid code: it looks like XXXX-XXXX"))?;
        let key = decode_key(browser_key)?;
        let mut map = self.lock();
        let Some(session) = map.values_mut().find(|s| s.user_code == code) else {
            drop(map);
            if !self.note_failed_claim() {
                bail!("too many attempts; wait a minute");
            }
            bail!("no pairing with that code: check it, or run `reddttytui pair` again");
        };
        if session.claim_token.is_some() {
            bail!("that code was already used by another browser; run `reddttytui pair` again");
        }
        let token = new_device_code();
        session.browser_key = Some(URL_SAFE_NO_PAD.encode(&key));
        session.claim_token = Some(token.clone());
        let remaining = TTL.saturating_sub(session.created.elapsed()).as_secs();
        Ok(Claimed {
            claim_token: token,
            fingerprint: fingerprint(&key),
            expires_in: remaining,
        })
    }

    pub fn cli_poll(&self, device_code: &str) -> CliPoll {
        let map = self.lock();
        match map.get(device_code) {
            None => CliPoll::Expired,
            Some(s) => match &s.browser_key {
                None => CliPoll::Pending,
                Some(key) => CliPoll::Claimed {
                    browser_key: key.clone(),
                    fingerprint: decode_key(key).map(|k| fingerprint(&k)).unwrap_or_default(),
                },
            },
        }
    }

    pub fn complete(&self, device_code: &str, sealed: Sealed) -> Result<()> {
        if sealed.ciphertext.len() > MAX_CIPHERTEXT {
            bail!("the sealed account is too large");
        }
        decode_key(&sealed.cli_key)?;
        let mut map = self.lock();
        let session = map
            .get_mut(device_code)
            .ok_or_else(|| anyhow!("this pairing expired; run `reddttytui pair` again"))?;
        if session.browser_key.is_none() {
            bail!("no browser has entered the code yet");
        }
        session.sealed = Some(sealed);
        Ok(())
    }

    pub fn deny(&self, device_code: &str) {
        if let Some(s) = self.lock().get_mut(device_code) {
            s.denied = true;
        }
    }

    /// Hands the ciphertext over once, then forgets the session.
    pub fn browser_poll(&self, claim_token: &str) -> BrowserPoll {
        let mut map = self.lock();
        let Some((device, session)) = map
            .iter()
            .find(|(_, s)| s.claim_token.as_deref() == Some(claim_token))
            .map(|(k, s)| (k.clone(), s))
        else {
            return BrowserPoll::Expired;
        };
        if session.denied {
            map.remove(&device);
            return BrowserPoll::Denied;
        }
        match session.sealed.clone() {
            None => BrowserPoll::Pending,
            Some(sealed) => {
                map.remove(&device);
                BrowserPoll::Done(sealed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> PairedAccount {
        PairedAccount {
            v: 1,
            kind: "session".into(),
            label: None,
            username: Some("me".into()),
            cookie: Some("reddit_session=abc".into()),
            client_id: None,
            client_secret: None,
            refresh_token: None,
        }
    }

    /// The browser's half, done here with aws-lc-rs exactly as WebCrypto does it.
    fn browser_open(mine: EphemeralPrivateKey, user_code: &str, sealed: &Sealed) -> PairedAccount {
        let cli_key = URL_SAFE_NO_PAD.decode(&sealed.cli_key).unwrap();
        let key = agreement::agree_ephemeral(
            mine,
            UnparsedPublicKey::new(&ECDH_P256, cli_key.as_slice()),
            anyhow!("refused"),
            |shared| aead_key(shared, user_code),
        )
        .unwrap();
        let nonce: [u8; 12] = URL_SAFE_NO_PAD
            .decode(&sealed.nonce)
            .unwrap()
            .try_into()
            .unwrap();
        let mut data = URL_SAFE_NO_PAD.decode(&sealed.ciphertext).unwrap();
        let plain = key
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(CONTEXT),
                &mut data,
            )
            .unwrap();
        serde_json::from_slice(plain).unwrap()
    }

    #[test]
    fn codes_are_short_typeable_and_normalised() {
        let code = new_user_code();
        assert_eq!(code.len(), 9);
        assert_eq!(
            normalize_user_code(&code.to_lowercase().replace('-', " ")),
            Some(code.clone())
        );
        assert_eq!(normalize_user_code("ABCD-1234"), None);
        assert_eq!(normalize_user_code("BCDF"), None);
    }

    #[test]
    fn full_flow_relays_only_ciphertext_once() {
        let relay = Relay::default();
        let started = relay.start().unwrap();
        assert_eq!(relay.cli_poll(&started.device_code), CliPoll::Pending);

        let rng = SystemRandom::new();
        let browser = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
        let browser_pub = URL_SAFE_NO_PAD.encode(browser.compute_public_key().unwrap().as_ref());
        let typed = started.user_code.to_lowercase();
        let claimed = relay.claim(&typed, &browser_pub).unwrap();
        assert!(
            relay.claim(&started.user_code, &browser_pub).is_err(),
            "a code works once"
        );
        assert_eq!(
            relay.browser_poll(&claimed.claim_token),
            BrowserPoll::Pending
        );

        let CliPoll::Claimed {
            browser_key,
            fingerprint: fp,
        } = relay.cli_poll(&started.device_code)
        else {
            panic!("expected claimed");
        };
        assert_eq!(
            fp, claimed.fingerprint,
            "both sides show the same fingerprint"
        );
        let sealed = seal_for(&browser_key, &started.user_code, &account()).unwrap();
        assert!(!sealed.ciphertext.contains("abc"));
        relay.complete(&started.device_code, sealed).unwrap();

        let BrowserPoll::Done(got) = relay.browser_poll(&claimed.claim_token) else {
            panic!("expected done");
        };
        assert_eq!(browser_open(browser, &started.user_code, &got), account());
        assert_eq!(
            relay.browser_poll(&claimed.claim_token),
            BrowserPoll::Expired,
            "delivered once"
        );
        assert_eq!(relay.cli_poll(&started.device_code), CliPoll::Expired);
    }

    #[test]
    fn wrong_code_and_denial() {
        let relay = Relay::default();
        let started = relay.start().unwrap();
        let rng = SystemRandom::new();
        let browser = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
        let key = URL_SAFE_NO_PAD.encode(browser.compute_public_key().unwrap().as_ref());
        assert!(relay.claim("BCDF-GHJK", &key).is_err() || started.user_code == "BCDF-GHJK");
        let claimed = relay.claim(&started.user_code, &key).unwrap();
        relay.deny(&started.device_code);
        assert_eq!(
            relay.browser_poll(&claimed.claim_token),
            BrowserPoll::Denied
        );
    }
}
