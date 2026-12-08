//! Sign in to pit.world groups.
//!
//! The same flow as the `pitnews` CLI: CoinPay's OAuth device flow with the
//! public client the server advertises at `/api/v1/meta`, then CoinPay's
//! access token is traded for a pit `pn_` token at `/api/v1/auth/coinpay` and
//! handed back to CoinPay. A token made at /settings (or saved by `pitnews
//! login`) works too.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use super::{Account, AccountKind};
use crate::providers::pitnews::{BOOTSTRAP_NAME, DEFAULT_HOST_TEMPLATE};

fn base() -> String {
    std::env::var("REDDTTYTUI_PIT_HOST_TEMPLATE")
        .unwrap_or_else(|_| DEFAULT_HOST_TEMPLATE.to_string())
        .replace("{name}", BOOTSTRAP_NAME)
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(format!(
            "reddttytui/{} (pit.world groups)",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout(Duration::from_secs(20))
        .build()?)
}

/// A device code waiting for the person to approve it at CoinPay.
#[derive(Clone, Debug)]
pub struct PitDevice {
    pub user_code: String,
    pub verification_uri: String,
    device_code: String,
    client_id: String,
    issuer: String,
    interval: u64,
    expires_at: Instant,
}

/// Ask CoinPay for a device code.
pub async fn device_start() -> Result<PitDevice> {
    let http = client()?;
    let meta: Value = http
        .get(format!("{}/api/v1/meta", base()))
        .send()
        .await?
        .json()
        .await
        .context("pit.world groups did not answer /api/v1/meta")?;
    let client_id = meta
        .pointer("/coinpay/cli_client_id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("pit.world groups has no device sign-in; make a token at /settings and use it instead"))?
        .to_string();
    let issuer = meta
        .pointer("/coinpay/issuer")
        .and_then(Value::as_str)
        .unwrap_or("https://coinpayportal.com")
        .trim_end_matches('/')
        .to_string();
    let response = http
        .post(format!("{issuer}/api/oauth/device_authorization"))
        .form(&[
            ("client_id", client_id.as_str()),
            ("scope", "openid profile email"),
        ])
        .send()
        .await?;
    let d: Value = response.json().await.unwrap_or(Value::Null);
    let device_code = d
        .get("device_code")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            anyhow!(
                "CoinPay refused the device request: {}",
                d.get("error_description")
                    .or_else(|| d.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or("no reason given")
            )
        })?
        .to_string();
    Ok(PitDevice {
        user_code: d
            .get("user_code")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        verification_uri: d
            .get("verification_uri_complete")
            .or_else(|| d.get("verification_uri"))
            .and_then(Value::as_str)
            .unwrap_or("https://coinpayportal.com/device")
            .to_string(),
        device_code,
        client_id,
        issuer,
        interval: d
            .get("interval")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .max(2),
        expires_at: Instant::now()
            + Duration::from_secs(d.get("expires_in").and_then(Value::as_u64).unwrap_or(600)),
    })
}

/// Wait for approval, then trade CoinPay's token for a pit token.
pub async fn device_finish(device: PitDevice) -> Result<Account> {
    let http = client()?;
    let mut wait = device.interval;
    while Instant::now() < device.expires_at {
        tokio::time::sleep(Duration::from_secs(wait)).await;
        let response = http
            .post(format!("{}/api/oauth/token", device.issuer))
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("device_code", device.device_code.as_str()),
                ("client_id", device.client_id.as_str()),
            ])
            .send()
            .await?;
        let ok = response.status().is_success();
        let t: Value = response.json().await.unwrap_or(Value::Null);
        if ok && let Some(access) = t.get("access_token").and_then(Value::as_str) {
            let mine: Value = http
                .post(format!("{}/api/v1/auth/coinpay", base()))
                .json(&json!({ "access_token": access, "label": "reddttytui" }))
                .send()
                .await?
                .json()
                .await
                .context("pit.world groups did not accept the CoinPay sign-in")?;
            // CoinPay's token only proved who you are: hand it back.
            let _ = http
                .post(format!("{}/api/oauth/revoke", device.issuer))
                .form(&[("token", access), ("client_id", device.client_id.as_str())])
                .send()
                .await;
            let token = mine.get("token").and_then(Value::as_str).ok_or_else(|| {
                anyhow!(
                    "pit.world groups refused the sign-in: {}",
                    mine.get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("no token")
                )
            })?;
            let handle = mine
                .get("handle")
                .and_then(Value::as_str)
                .map(str::to_string);
            return Ok(account(Some(token.to_string()), handle));
        }
        match t.get("error").and_then(Value::as_str) {
            Some("authorization_pending") | None => {}
            Some("slow_down") => wait += 5,
            Some(other) => bail!(
                "sign-in failed: {}",
                t.get("error_description")
                    .and_then(Value::as_str)
                    .unwrap_or(other)
            ),
        }
    }
    bail!("the code expired before it was approved; try again")
}

/// Check a `pn_` token and learn its handle.
pub async fn token_login(token: &str) -> Result<Account> {
    let token = token.trim();
    if !token.starts_with("pn_") {
        bail!("a pit.world groups token starts with pn_ (make one at /settings)");
    }
    let response = client()?
        .get(format!("{}/api/v1/me", base()))
        .bearer_auth(token)
        .send()
        .await?;
    if !response.status().is_success() {
        bail!(
            "pit.world groups rejected that token (HTTP {})",
            response.status().as_u16()
        );
    }
    let me: Value = response.json().await?;
    let handle = me.get("handle").and_then(Value::as_str).map(str::to_string);
    Ok(account(Some(token.to_string()), handle))
}

/// Read-only access: no account needed.
pub fn anonymous() -> Account {
    account(None, None)
}

fn account(token: Option<String>, handle: Option<String>) -> Account {
    Account::new(AccountKind::PitNews { token }, handle)
}

/// The token `pitnews login` saved, if any.
pub fn pitnews_cli_token() -> Option<String> {
    let dir = std::env::var_os("PITNEWS_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(std::path::PathBuf::from)
                .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
                .map(|c| c.join("pitnews"))
        })?;
    let text = std::fs::read_to_string(dir.join("config.json")).ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    json.get("token")
        .and_then(Value::as_str)
        .filter(|t| t.starts_with("pn_"))
        .map(str::to_string)
}
