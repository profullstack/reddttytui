//! Device pairing: carry one saved account to the web app.
//!
//! `reddttytui pair` serialises an account, encrypts it with AES-256-GCM under
//! a fresh random key, and prints one link:
//!
//! ```text
//! https://reddttytui.pwa.pit.world/#/pair/v1.<key>.<nonce>.<ciphertext>
//! ```
//!
//! Everything after `#` is the URL fragment. Browsers never send it in a
//! request, so neither the key nor the ciphertext reaches a server or its
//! logs. The web app decrypts it with WebCrypto and keeps the account in that
//! browser's localStorage only.
//!
//! On each API call the web app sends the account back in the
//! [`HEADER`] request header (base64url JSON, HTTPS only). The public server
//! uses it for that request's upstream calls and then drops it: it is never
//! stored, cached, or logged.

use std::fmt;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::accounts::{Account, AccountKind};
use crate::config::Settings;
use crate::config::settings::RedditCredentials;
use crate::providers::{self, ContentProvider};

/// Request header that carries a paired account (lower case, as HTTP/2 sends it).
pub const HEADER: &str = "x-reddtty-account";
/// Largest header value accepted, in bytes (base64url text).
pub const MAX_HEADER_BYTES: usize = 8 * 1024;
/// Default web app for `reddttytui pair`.
pub const DEFAULT_WEB_URL: &str = "https://reddttytui.pwa.pit.world";
/// Version tag of the link payload and of the account JSON.
pub const VERSION: u8 = 1;
/// Associated data bound into every ciphertext.
pub const AAD: &[u8] = b"reddttytui-pair-v1";

const MAX_COOKIE: usize = 4096;
const MAX_TOKEN: usize = 512;
const MAX_CLIENT_ID: usize = 128;
const MAX_LABEL: usize = 80;
const MAX_USERNAME: usize = 32;

/// One account as it travels in a pairing link and in [`HEADER`].
///
/// Only kinds that need the user's own credential can be paired: an Old
/// Reddit session (`session`) and Reddit OAuth (`oauth`). Redlib accounts are
/// refused because the public server would fetch an arbitrary host for them;
/// demo data needs no pairing.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairedAccount {
    pub v: u8,
    /// `session` or `oauth`.
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cookie: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

/// Secrets never appear in debug output.
impl fmt::Debug for PairedAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairedAccount")
            .field("v", &self.v)
            .field("kind", &self.kind)
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

/// Why a [`HEADER`] value was refused. Messages never echo the value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderError {
    TooLarge,
    Encoding,
    Json,
    UnknownKind,
    Invalid,
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooLarge => "the paired account header is too large",
            Self::Encoding => "the paired account header is not base64url",
            Self::Json => "the paired account header is not valid account JSON",
            Self::UnknownKind => {
                "unknown paired account kind (only session and oauth can be paired)"
            }
            Self::Invalid => "the paired account header has missing or invalid fields",
        })
    }
}

impl std::error::Error for HeaderError {}

fn clean_text(value: &str, max: usize) -> bool {
    !value.is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

fn clean_token(value: &str, max: usize) -> bool {
    !value.is_empty() && value.len() <= max && value.bytes().all(|b| b.is_ascii_graphic())
}

impl PairedAccount {
    /// The pairable view of a saved account.
    pub fn from_account(account: &Account) -> Result<Self> {
        let base = Self {
            v: VERSION,
            kind: String::new(),
            label: Some(account.display()).filter(|l| clean_text(l, MAX_LABEL)),
            username: account.username.clone().filter(|u| !u.is_empty()),
            cookie: None,
            client_id: None,
            client_secret: None,
            refresh_token: None,
        };
        let paired = match &account.kind {
            AccountKind::OldRedditSession { cookie } => Self {
                kind: "session".into(),
                cookie: Some(cookie.clone()),
                ..base
            },
            AccountKind::RedditOAuth {
                client_id,
                client_secret,
                refresh_token,
                ..
            } => Self {
                kind: "oauth".into(),
                client_id: Some(client_id.clone()),
                client_secret: client_secret.clone().filter(|s| !s.is_empty()),
                refresh_token: Some(refresh_token.clone()),
                ..base
            },
            AccountKind::PitNews { .. } => bail!(
                "pit.world groups accounts are not paired: the newsgroups have their own web app at social.<name>.pit.world."
            ),
            AccountKind::Redlib { .. } => bail!(
                "Redlib accounts cannot be paired: the web app reads the public archive, and a Redlib instance needs no sign-in. Pair an Old Reddit session or Reddit OAuth account."
            ),
            AccountKind::Demo => {
                bail!(
                    "the demo account has nothing to pair; the web app already shows public posts"
                )
            }
        };
        paired
            .validate()
            .map_err(|e| anyhow!("this account cannot be paired: {e}"))?;
        Ok(paired)
    }

    /// Check version, kind, required fields and sizes.
    pub fn validate(&self) -> Result<(), HeaderError> {
        if self.v != VERSION {
            return Err(HeaderError::Invalid);
        }
        if let Some(label) = &self.label
            && !clean_text(label, MAX_LABEL)
        {
            return Err(HeaderError::Invalid);
        }
        if let Some(name) = &self.username
            && (name.is_empty()
                || name.len() > MAX_USERNAME
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        {
            return Err(HeaderError::Invalid);
        }
        match self.kind.as_str() {
            "session" => {
                let cookie = self.cookie.as_deref().ok_or(HeaderError::Invalid)?;
                if self.client_id.is_some()
                    || self.client_secret.is_some()
                    || self.refresh_token.is_some()
                    || cookie.len() > MAX_COOKIE
                    || crate::providers::html::client::normalize_cookie(cookie).is_err()
                {
                    return Err(HeaderError::Invalid);
                }
            }
            "oauth" => {
                let id = self.client_id.as_deref().ok_or(HeaderError::Invalid)?;
                let refresh = self.refresh_token.as_deref().ok_or(HeaderError::Invalid)?;
                if self.cookie.is_some()
                    || !clean_token(id, MAX_CLIENT_ID)
                    || !clean_token(refresh, MAX_TOKEN)
                    || self
                        .client_secret
                        .as_deref()
                        .is_some_and(|s| !clean_token(s, MAX_TOKEN))
                {
                    return Err(HeaderError::Invalid);
                }
            }
            _ => return Err(HeaderError::UnknownKind),
        }
        Ok(())
    }

    /// A provider for this account, built fresh for one request. It holds the
    /// credential only as long as the caller keeps it.
    pub fn provider(&self, settings: &Settings) -> Arc<dyn ContentProvider> {
        let setup = match self.kind.as_str() {
            "oauth" => providers::reddit_provider_from(
                RedditCredentials {
                    client_id: self.client_id.clone().unwrap_or_default(),
                    client_secret: self.client_secret.clone().unwrap_or_default(),
                    refresh_token: self.refresh_token.clone(),
                    username: self.username.clone(),
                    user_agent: settings.reddit.user_agent.clone(),
                },
                Vec::new(),
            ),
            _ => providers::old_reddit_provider_with(settings, self.cookie.clone(), Vec::new()),
        };
        setup.provider
    }

    /// The JSON the web app stores and sends back.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("account JSON")
    }

    /// Value for [`HEADER`]: base64url (no padding) of [`Self::to_json`].
    pub fn to_header(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.to_json())
    }
}

/// Parse and validate a [`HEADER`] value. Errors never contain the value.
pub fn parse_header(raw: &[u8]) -> Result<PairedAccount, HeaderError> {
    if raw.len() > MAX_HEADER_BYTES {
        return Err(HeaderError::TooLarge);
    }
    let raw = std::str::from_utf8(raw).map_err(|_| HeaderError::Encoding)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(raw.trim().trim_end_matches('='))
        .map_err(|_| HeaderError::Encoding)?;
    // Peek at the kind first so an unknown kind gets its own error.
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| HeaderError::Json)?;
    match value.get("kind").and_then(|k| k.as_str()) {
        Some("session" | "oauth") => {}
        Some(_) => return Err(HeaderError::UnknownKind),
        None => return Err(HeaderError::Json),
    }
    let account: PairedAccount = serde_json::from_value(value).map_err(|_| HeaderError::Json)?;
    account.validate()?;
    Ok(account)
}

/// Encrypt with a caller-chosen key and nonce. Use [`seal`]; this exists so a
/// fixed test vector can be checked against the web app's decryptor.
pub fn seal_with(account: &PairedAccount, key: &[u8; 32], nonce: &[u8; 12]) -> Result<String> {
    let sealing = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, key).map_err(|_| anyhow!("could not set up AES-GCM"))?,
    );
    let mut buffer = account.to_json().into_bytes();
    sealing
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(*nonce),
            Aad::from(AAD),
            &mut buffer,
        )
        .map_err(|_| anyhow!("could not encrypt the account"))?;
    Ok(format!(
        "v{VERSION}.{}.{}.{}",
        URL_SAFE_NO_PAD.encode(key),
        URL_SAFE_NO_PAD.encode(nonce),
        URL_SAFE_NO_PAD.encode(&buffer)
    ))
}

/// Encrypt under a fresh random 256-bit key and 96-bit nonce.
pub fn seal(account: &PairedAccount) -> Result<String> {
    let mut key = [0u8; 32];
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut key).map_err(|_| anyhow!("no system randomness"))?;
    getrandom::fill(&mut nonce).map_err(|_| anyhow!("no system randomness"))?;
    seal_with(account, &key, &nonce)
}

/// Decrypt a link payload (`v1.<key>.<nonce>.<ciphertext>`).
pub fn open(payload: &str) -> Result<PairedAccount> {
    let parts: Vec<&str> = payload.trim().split('.').collect();
    let [version, key, nonce, sealed] = parts.as_slice() else {
        bail!("not a pairing payload");
    };
    if *version != format!("v{VERSION}") {
        bail!("unsupported pairing payload version");
    }
    let decode = |s: &str| {
        URL_SAFE_NO_PAD
            .decode(s)
            .map_err(|_| anyhow!("bad base64url"))
    };
    let key: [u8; 32] = decode(key)?
        .try_into()
        .map_err(|_| anyhow!("bad key length"))?;
    let nonce: [u8; 12] = decode(nonce)?
        .try_into()
        .map_err(|_| anyhow!("bad nonce length"))?;
    let mut buffer = decode(sealed)?;
    let opening = LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, &key).map_err(|_| anyhow!("could not set up AES-GCM"))?,
    );
    let plain = opening
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(AAD),
            &mut buffer,
        )
        .map_err(|_| anyhow!("the pairing payload does not decrypt"))?;
    let account: PairedAccount =
        serde_json::from_slice(plain).map_err(|_| anyhow!("the pairing payload is not JSON"))?;
    account.validate().map_err(|e| anyhow!("{e}"))?;
    Ok(account)
}

/// `https://host/#/pair/<payload>`, from a base URL with or without a path.
pub fn pair_url(base: &str, payload: &str) -> Result<String> {
    let parsed =
        url::Url::parse(base.trim()).map_err(|_| anyhow!("invalid web app URL `{base}`"))?;
    let local = parsed
        .host_str()
        .is_some_and(|h| matches!(h, "localhost" | "127.0.0.1" | "[::1]"));
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && local) {
        bail!("the web app URL must use https (http only for localhost)");
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        bail!("the web app URL must not have a query or fragment");
    }
    let mut base = parsed.to_string();
    if !base.ends_with('/') {
        base.push('/');
    }
    Ok(format!("{base}#/pair/{payload}"))
}

/// The link as a terminal QR code (two modules per character cell), or
/// `None` when it would be too big to scan from a terminal.
pub fn qr_lines(text: &str) -> Option<Vec<String>> {
    use qrcodegen::{QrCode, QrCodeEcc};
    let code = QrCode::encode_text(text, QrCodeEcc::Low).ok()?;
    let size = code.size();
    if size > 101 {
        return None;
    }
    let quiet = 2;
    let dark = |x: i32, y: i32| code.get_module(x, y);
    let mut lines = Vec::new();
    let mut y = -quiet;
    while y < size + quiet {
        let mut line = String::new();
        for x in -quiet..size + quiet {
            // Light-on-dark terminals: draw light modules, leave dark ones blank.
            let top = !dark(x, y);
            let bottom = !dark(x, y + 1);
            line.push(match (top, bottom) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        lines.push(line);
        y += 2;
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn session() -> PairedAccount {
        PairedAccount {
            v: 1,
            kind: "session".into(),
            label: Some("u/alice · Old Reddit".into()),
            username: Some("alice".into()),
            cookie: Some("reddit_session=supersecretcookievalue".into()),
            client_id: None,
            client_secret: None,
            refresh_token: None,
        }
    }

    fn oauth() -> PairedAccount {
        PairedAccount {
            v: 1,
            kind: "oauth".into(),
            label: None,
            username: Some("bob".into()),
            cookie: None,
            client_id: Some("client-id-1234567".into()),
            client_secret: None,
            refresh_token: Some("refresh-token-abcdefgh".into()),
        }
    }

    #[test]
    fn payload_round_trips_and_is_fresh_each_time() {
        for account in [session(), oauth()] {
            let a = seal(&account).unwrap();
            let b = seal(&account).unwrap();
            assert_ne!(a, b, "fresh key and nonce per link");
            assert!(a.starts_with("v1."));
            assert!(!a.contains("supersecret") && !a.contains("refresh-token"));
            assert_eq!(open(&a).unwrap(), account);
        }
    }

    #[test]
    fn tampering_or_a_wrong_key_fails() {
        let payload = seal(&session()).unwrap();
        let mut parts: Vec<String> = payload.split('.').map(str::to_string).collect();
        let mut sealed = URL_SAFE_NO_PAD.decode(&parts[3]).unwrap();
        sealed[0] ^= 1;
        parts[3] = URL_SAFE_NO_PAD.encode(&sealed);
        assert!(open(&parts.join(".")).is_err());
        let other = seal(&session()).unwrap();
        let other_key = other.split('.').nth(1).unwrap();
        let mut swapped: Vec<&str> = payload.split('.').collect();
        swapped[1] = other_key;
        assert!(open(&swapped.join(".")).is_err());
        assert!(open("v2.a.b.c").is_err());
        assert!(open("nonsense").is_err());
    }

    /// The same vector is decrypted by the web app's code in
    /// `tests/web/pair.test.mjs`; both sides must agree.
    #[test]
    fn fixed_vector_matches_the_web_fixture() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/pair-vector.json")).unwrap();
        let key: [u8; 32] = std::array::from_fn(|i| i as u8);
        let nonce: [u8; 12] = std::array::from_fn(|i| (0xa0 + i) as u8);
        let account: PairedAccount = serde_json::from_value(fixture["account"].clone()).unwrap();
        let payload = seal_with(&account, &key, &nonce).unwrap();
        assert_eq!(payload, fixture["payload"].as_str().unwrap());
        assert_eq!(open(&payload).unwrap(), account);
        assert_eq!(account.to_header(), fixture["header"].as_str().unwrap());
    }

    #[test]
    fn header_parsing_and_validation() {
        let good = session();
        assert_eq!(parse_header(good.to_header().as_bytes()).unwrap(), good);
        assert_eq!(
            parse_header(oauth().to_header().as_bytes()).unwrap(),
            oauth()
        );

        let enc = |v: serde_json::Value| URL_SAFE_NO_PAD.encode(v.to_string());
        assert_eq!(
            parse_header(
                enc(serde_json::json!({"v":1,"kind":"redlib","instance":"https://x"})).as_bytes()
            ),
            Err(HeaderError::UnknownKind)
        );
        assert_eq!(
            parse_header(enc(serde_json::json!({"v":1,"kind":"demo"})).as_bytes()),
            Err(HeaderError::UnknownKind)
        );
        assert_eq!(
            parse_header(enc(serde_json::json!({"v":1,"cookie":"a"})).as_bytes()),
            Err(HeaderError::Json)
        );
        assert_eq!(
            parse_header(
                enc(serde_json::json!({"v":1,"kind":"session","cookie":"a","extra":1})).as_bytes()
            ),
            Err(HeaderError::Json),
            "unknown fields are refused"
        );
        assert_eq!(
            parse_header(enc(serde_json::json!({"v":2,"kind":"session","cookie":"a"})).as_bytes()),
            Err(HeaderError::Invalid)
        );
        assert_eq!(
            parse_header(enc(serde_json::json!({"v":1,"kind":"session"})).as_bytes()),
            Err(HeaderError::Invalid)
        );
        assert_eq!(
            parse_header(
                enc(serde_json::json!({"v":1,"kind":"session","cookie":"a\r\nX-Evil: 1"}))
                    .as_bytes()
            ),
            Err(HeaderError::Invalid)
        );
        assert_eq!(
            parse_header(enc(serde_json::json!({"v":1,"kind":"oauth","client_id":"x"})).as_bytes()),
            Err(HeaderError::Invalid)
        );
        assert_eq!(
            parse_header(enc(serde_json::json!({"v":1,"kind":"oauth","client_id":"x","refresh_token":"has space"})).as_bytes()),
            Err(HeaderError::Invalid)
        );
        assert_eq!(
            parse_header(
                enc(serde_json::json!({"v":1,"kind":"session","cookie":"a","username":"../x"}))
                    .as_bytes()
            ),
            Err(HeaderError::Invalid)
        );
        assert_eq!(parse_header(b"%%%"), Err(HeaderError::Encoding));
        assert_eq!(parse_header(&[0xff, 0xfe]), Err(HeaderError::Encoding));
        let big = "A".repeat(MAX_HEADER_BYTES + 1);
        assert_eq!(parse_header(big.as_bytes()), Err(HeaderError::TooLarge));
        // Errors never echo the value.
        let secret = enc(serde_json::json!({"v":1,"kind":"session","cookie":"topsecret\nx"}));
        let message = parse_header(secret.as_bytes()).unwrap_err().to_string();
        assert!(!message.contains("topsecret"));
        assert!(!format!("{good:?}").contains("supersecret"));
    }

    #[test]
    fn only_credential_accounts_can_be_paired() {
        let saved = Account::new(
            AccountKind::OldRedditSession {
                cookie: "reddit_session=supersecretcookievalue".into(),
            },
            Some("alice".into()),
        );
        let paired = PairedAccount::from_account(&saved).unwrap();
        assert_eq!(paired.kind, "session");
        assert_eq!(paired.username.as_deref(), Some("alice"));
        assert!(PairedAccount::from_account(&Account::demo()).is_err());
        assert!(
            PairedAccount::from_account(&Account::redlib("https://redlib.example").unwrap())
                .is_err()
        );
    }

    #[test]
    fn links_and_qr() {
        assert_eq!(
            pair_url("https://reddttytui.pwa.pit.world", "v1.a.b.c").unwrap(),
            "https://reddttytui.pwa.pit.world/#/pair/v1.a.b.c"
        );
        assert_eq!(
            pair_url("https://example.com/app", "p").unwrap(),
            "https://example.com/app/#/pair/p"
        );
        assert!(pair_url("http://127.0.0.1:8787", "p").is_ok());
        assert!(pair_url("http://example.com", "p").is_err());
        assert!(pair_url("https://example.com/?x=1", "p").is_err());
        assert!(pair_url("not a url", "p").is_err());
        let lines = qr_lines("https://reddttytui.pwa.pit.world/#/pair/v1.x").unwrap();
        assert!(lines.len() > 10);
        assert!(
            qr_lines(&"x".repeat(2900)).is_none(),
            "too dense for a terminal"
        );
    }
}
