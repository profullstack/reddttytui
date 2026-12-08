//! Login flows.
//!
//! 1. **Reddit OAuth (authorization code)** for users who already hold an
//!    approved app `client_id` (installed apps have no secret). A localhost
//!    listener catches the redirect; over SSH the user can paste the full
//!    redirected URL or just the code instead.
//! 2. **Old Reddit browser session**: the user pastes their own
//!    `reddit_session` cookie; it is verified against `/api/me.json`.
//!
//! Secrets are never logged.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use reqwest::header::COOKIE;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

use super::{Account, AccountKind};
use crate::config::Settings;
use crate::providers::html::client::{cookie_header, normalize_cookie};

pub const DEFAULT_REDIRECT_URI: &str = "http://127.0.0.1:65010/reddit_callback";
pub const SCOPES: &str = "identity read mysubreddits history submit";
const AUTHORIZE_URL: &str = "https://www.reddit.com/api/v1/authorize";
const TOKEN_URL: &str = "https://www.reddit.com/api/v1/access_token";
const API_BASE: &str = "https://oauth.reddit.com";
const OLD_REDDIT: &str = "https://old.reddit.com";
const HTTP_TIMEOUT: Duration = Duration::from_secs(20);

/// An authorization-code login in progress.
#[derive(Clone)]
pub struct OAuthLogin {
    pub authorize_url: String,
    pub redirect_uri: String,
    pub state: String,
    client_id: String,
    client_secret: Option<String>,
    token_url: String,
    api_base: String,
}

impl std::fmt::Debug for OAuthLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthLogin")
            .field("authorize_url", &self.authorize_url)
            .field("redirect_uri", &self.redirect_uri)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "••••"),
            )
            .finish_non_exhaustive()
    }
}

impl OAuthLogin {
    /// Point the token exchange and identity lookup somewhere else (tests,
    /// self-hosted proxies speaking Reddit's OAuth API).
    pub fn with_endpoints(mut self, token_url: &str, api_base: &str) -> Self {
        self.token_url = token_url.to_string();
        self.api_base = api_base.trim_end_matches('/').to_string();
        self
    }

    pub fn client_id(&self) -> &str {
        &self.client_id
    }
}

/// Random hex string from the OS RNG.
pub fn random_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    if getrandom::fill(&mut buf).is_err() {
        // Extremely unlikely; fall back to a time-based value rather than panic.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        return format!("{nanos:032x}");
    }
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Start an authorization-code login. Open `authorize_url` in a browser.
pub fn oauth_begin(
    client_id: &str,
    client_secret: Option<&str>,
    redirect_uri: Option<&str>,
) -> OAuthLogin {
    let redirect_uri = redirect_uri
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or(DEFAULT_REDIRECT_URI)
        .to_string();
    let state = random_token(16);
    let client_id = client_id.trim().to_string();
    let mut url = Url::parse(AUTHORIZE_URL).expect("static URL");
    url.query_pairs_mut()
        .append_pair("client_id", &client_id)
        .append_pair("response_type", "code")
        .append_pair("state", &state)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("duration", "permanent")
        .append_pair("scope", SCOPES);
    OAuthLogin {
        authorize_url: url.to_string(),
        redirect_uri,
        state,
        client_id,
        client_secret: client_secret
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        token_url: TOKEN_URL.into(),
        api_base: API_BASE.into(),
    }
}

/// Extract the authorization code from a pasted redirect URL, a query string
/// or a bare code. A `state` present in the input must match.
pub fn parse_callback(input: &str, expected_state: &str) -> Result<String> {
    let input = input.trim();
    if input.is_empty() {
        bail!("nothing was pasted");
    }
    let looks_like_query = input.contains("code=") || input.contains("error=");
    if !looks_like_query {
        let code = input.trim_end_matches("#_");
        if code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Ok(code.to_string());
        }
        bail!("that does not look like an authorization code or a redirect URL");
    }
    let query = match Url::parse(input) {
        Ok(url) => url.query().unwrap_or_default().to_string(),
        Err(_) => {
            let after = input.split_once('?').map(|(_, q)| q).unwrap_or(input);
            after.split('#').next().unwrap_or_default().to_string()
        }
    };
    let mut code = None;
    let mut state = None;
    let mut error = None;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "code" => code = Some(value.trim_end_matches("#_").to_string()),
            "state" => state = Some(value.into_owned()),
            "error" => error = Some(value.into_owned()),
            _ => {}
        }
    }
    if let Some(error) = error {
        if error == "access_denied" {
            bail!("Reddit reports that access was declined");
        }
        bail!("Reddit returned an OAuth error: {error}");
    }
    if let Some(state) = state
        && state != expected_state
    {
        bail!("the OAuth state does not match this login (stale or forged redirect)");
    }
    code.filter(|c| !c.is_empty())
        .ok_or_else(|| anyhow!("the redirect URL has no `code` parameter"))
}

fn loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]" | "::1")
}

/// Wait for Reddit's redirect on the loopback address in `redirect_uri`.
pub async fn oauth_wait_localhost(login: &OAuthLogin, timeout: Duration) -> Result<String> {
    let redirect = Url::parse(&login.redirect_uri).context("invalid redirect URI")?;
    if redirect.scheme() != "http" {
        bail!("the localhost listener needs an http:// loopback redirect URI");
    }
    let host = redirect.host_str().unwrap_or_default().to_string();
    if !loopback_host(&host) {
        bail!("redirect URI host `{host}` is not this machine; paste the redirected URL instead");
    }
    let port = redirect.port_or_known_default().unwrap_or(80);
    let bind_host = if host == "localhost" {
        "127.0.0.1".to_string()
    } else {
        host.trim_matches(|c| c == '[' || c == ']').to_string()
    };
    let listener = tokio::net::TcpListener::bind((bind_host.as_str(), port))
        .await
        .with_context(|| format!("could not listen on {bind_host}:{port}"))?;
    let path = redirect.path().to_string();
    tokio::time::timeout(timeout, accept_callback(listener, &path, &login.state))
        .await
        .map_err(|_| anyhow!("timed out waiting for the Reddit redirect"))?
}

async fn accept_callback(
    listener: tokio::net::TcpListener,
    path: &str,
    state: &str,
) -> Result<String> {
    loop {
        let (mut stream, _) = listener.accept().await?;
        let mut buf = Vec::with_capacity(2048);
        let mut chunk = [0u8; 1024];
        while buf.len() < 16 * 1024 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await {
                Ok(Ok(0)) | Err(_) | Ok(Err(_)) => break,
                Ok(Ok(n)) => buf.extend_from_slice(&chunk[..n]),
            }
        }
        let request = String::from_utf8_lossy(&buf);
        let target = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("/")
            .to_string();
        let request_path = target.split('?').next().unwrap_or("/");
        if request_path != path {
            let _ = stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await;
            continue;
        }
        let result = parse_callback(&format!("http://localhost{target}"), state);
        let (status, message) = match &result {
            Ok(_) => (
                "200 OK",
                "Signed in. You can close this tab and return to ReddTTYtui.",
            ),
            Err(_) => (
                "400 Bad Request",
                "Sign-in failed. Return to ReddTTYtui for details.",
            ),
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>ReddTTYtui</title><body style=\"font-family:system-ui;background:#0b0b0f;color:#e7e7ea;display:grid;place-items:center;height:100vh;margin:0\"><p>{message}</p></body>"
        );
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        let _ = stream.shutdown().await;
        return result;
    }
}

fn http_client(settings: &Settings) -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(settings.reddit.user_agent.clone())
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("could not build HTTP client")
}

/// Exchange the code for a refresh token and look up the username.
pub async fn oauth_finish(
    login: &OAuthLogin,
    code_or_redirect_url: &str,
    settings: &Settings,
) -> Result<Account> {
    let code = parse_callback(code_or_redirect_url, &login.state)?;
    let http = http_client(settings)?;
    let response = http
        .post(&login.token_url)
        .basic_auth(
            &login.client_id,
            Some(login.client_secret.as_deref().unwrap_or("")),
        )
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", login.redirect_uri.as_str()),
        ])
        .send()
        .await
        .map_err(|e| anyhow!("could not reach the Reddit token endpoint: {e}"))?;
    let status = response.status();
    let json: Value = response
        .json()
        .await
        .map_err(|_| anyhow!("the token endpoint returned HTTP {status} without JSON"))?;
    if let Some(error) = json.get("error") {
        let error = error
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| error.to_string());
        bail!(
            "Reddit refused the code ({error}). Codes are single-use and expire quickly; check the client id, secret and redirect URI match the app."
        );
    }
    if !status.is_success() {
        bail!("the token endpoint returned HTTP {status}");
    }
    let access = json
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("the token response had no access_token"))?;
    let refresh = json
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            anyhow!("Reddit returned no refresh token (duration=permanent was not granted)")
        })?
        .to_string();
    let me: Value = http
        .get(format!("{}/api/v1/me", login.api_base))
        .bearer_auth(access)
        .send()
        .await
        .map_err(|e| anyhow!("could not look up the account: {e}"))?
        .json()
        .await
        .map_err(|_| anyhow!("the identity endpoint did not return JSON"))?;
    let username = me
        .get("name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|n| !n.is_empty());
    if username.is_none() {
        bail!("Reddit did not return a username (the `identity` scope is required)");
    }
    Ok(Account::new(
        AccountKind::RedditOAuth {
            client_id: login.client_id.clone(),
            client_secret: login.client_secret.clone(),
            refresh_token: refresh,
            redirect_uri: login.redirect_uri.clone(),
        },
        username,
    ))
}

/// Verify an Old Reddit session cookie and build the account.
pub async fn session_login(cookie: &str, settings: &Settings) -> Result<Account> {
    session_login_at(OLD_REDDIT, cookie, settings).await
}

/// [`session_login`] against another Old Reddit compatible base URL.
pub async fn session_login_at(base: &str, cookie: &str, settings: &Settings) -> Result<Account> {
    let normalized = normalize_cookie(cookie).map_err(|e| anyhow!("{e}"))?;
    let header = cookie_header(&normalized).map_err(|e| anyhow!("{e}"))?;
    let http = http_client(settings)?;
    let url = format!("{}/api/me.json", base.trim_end_matches('/'));
    let response = http
        .get(url)
        .header(COOKIE, header)
        .send()
        .await
        .map_err(|e| anyhow!("could not reach Old Reddit: {e}"))?;
    let status = response.status();
    if status.is_redirection() || status.as_u16() == 401 || status.as_u16() == 403 {
        bail!("Old Reddit rejected the session cookie (HTTP {status})");
    }
    if !status.is_success() {
        bail!("Old Reddit returned HTTP {status}");
    }
    let json: Value = response
        .json()
        .await
        .map_err(|_| anyhow!("Old Reddit did not return JSON (blocked or changed?)"))?;
    let username = json
        .pointer("/data/name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .ok_or_else(|| anyhow!("that cookie is not signed in (copy `reddit_session` from a logged-in old.reddit.com tab)"))?;
    Ok(Account::new(
        AccountKind::OldRedditSession { cookie: normalized },
        Some(username),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Tiny HTTP server: replies by path, records request heads.
    fn mock(routes: Vec<(&'static str, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = vec![0u8; 16 * 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .split('?')
                    .next()
                    .unwrap_or("/")
                    .to_string();
                log.lock().unwrap().push(head);
                let body = routes
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map(|(_, b)| *b)
                    .unwrap_or("{}");
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (base, seen)
    }

    #[test]
    fn authorize_url_has_the_required_parameters() {
        let login = oauth_begin(" abc123 ", None, None);
        let url = Url::parse(&login.authorize_url).unwrap();
        let pairs: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(url.host_str(), Some("www.reddit.com"));
        assert_eq!(pairs["client_id"], "abc123");
        assert_eq!(pairs["response_type"], "code");
        assert_eq!(pairs["duration"], "permanent");
        assert_eq!(pairs["scope"], SCOPES);
        assert_eq!(pairs["redirect_uri"], DEFAULT_REDIRECT_URI);
        assert_eq!(pairs["state"], login.state);
        assert_eq!(login.state.len(), 32);
        assert_ne!(oauth_begin("abc", None, None).state, login.state);
        let custom = oauth_begin("abc", Some("s"), Some("http://localhost:9000/cb"));
        assert_eq!(custom.redirect_uri, "http://localhost:9000/cb");
        assert!(!format!("{custom:?}").contains("\"s\""));
    }

    #[test]
    fn parses_codes_urls_and_errors() {
        let s = "st4te";
        assert_eq!(parse_callback("abcDEF-12_x", s).unwrap(), "abcDEF-12_x");
        assert_eq!(parse_callback("abc#_", s).unwrap(), "abc");
        assert_eq!(
            parse_callback(
                "http://127.0.0.1:65010/reddit_callback?state=st4te&code=XyZ#_",
                s
            )
            .unwrap(),
            "XyZ"
        );
        assert_eq!(parse_callback("?code=q1&state=st4te", s).unwrap(), "q1");
        assert_eq!(parse_callback("code=q2", s).unwrap(), "q2");
        assert!(parse_callback("http://x/cb?state=other&code=1", s).is_err());
        assert!(
            parse_callback("http://x/cb?error=access_denied&state=st4te", s)
                .unwrap_err()
                .to_string()
                .contains("declined")
        );
        assert!(parse_callback("http://x/cb?state=st4te", s).is_err());
        assert!(parse_callback("not a code!", s).is_err());
        assert!(parse_callback("  ", s).is_err());
    }

    #[tokio::test]
    async fn localhost_listener_catches_the_redirect() {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let redirect = format!("http://127.0.0.1:{port}/reddit_callback");
        let login = oauth_begin("cid", None, Some(&redirect));
        let waiter = {
            let login = login.clone();
            tokio::spawn(async move { oauth_wait_localhost(&login, Duration::from_secs(10)).await })
        };
        let client = reqwest::Client::new();
        let mut ok = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if client
                .get(format!("http://127.0.0.1:{port}/favicon.ico"))
                .send()
                .await
                .is_ok()
            {
                ok = true;
                break;
            }
        }
        assert!(ok, "listener did not start");
        let response = client
            .get(format!("{redirect}?state={}&code=the-code", login.state))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        assert_eq!(waiter.await.unwrap().unwrap(), "the-code");
    }

    #[tokio::test]
    async fn listener_refuses_non_loopback_redirects() {
        let login = oauth_begin("cid", None, Some("https://example.com/cb"));
        assert!(
            oauth_wait_localhost(&login, Duration::from_millis(50))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn oauth_finish_exchanges_code_and_reads_identity() {
        let (base, seen) = mock(vec![
            (
                "/api/v1/access_token",
                r#"{"access_token":"at","refresh_token":"rt-123456789","token_type":"bearer"}"#,
            ),
            ("/api/v1/me", r#"{"name":"alice"}"#),
        ]);
        let login = oauth_begin("cid", None, None)
            .with_endpoints(&format!("{base}/api/v1/access_token"), &base);
        let url = format!("{}?state={}&code=c0de", DEFAULT_REDIRECT_URI, login.state);
        let account = oauth_finish(&login, &url, &Settings::default())
            .await
            .unwrap();
        assert_eq!(account.id, "oauth-alice");
        assert_eq!(account.username.as_deref(), Some("alice"));
        match &account.kind {
            AccountKind::RedditOAuth {
                refresh_token,
                client_secret,
                redirect_uri,
                ..
            } => {
                assert_eq!(refresh_token, "rt-123456789");
                assert!(client_secret.is_none());
                assert_eq!(redirect_uri, DEFAULT_REDIRECT_URI);
            }
            other => panic!("unexpected {other:?}"),
        }
        let log = seen.lock().unwrap();
        assert!(log[0].contains("grant_type=authorization_code"));
        assert!(log[0].contains("code=c0de"));
        // Installed app: basic auth with the client id and an empty secret.
        assert!(
            log[0]
                .to_ascii_lowercase()
                .contains("authorization: basic y2lkog==")
        );
        assert!(
            log[1]
                .to_ascii_lowercase()
                .contains("authorization: bearer at")
        );
    }

    #[tokio::test]
    async fn session_login_sends_the_cookie_and_records_the_user() {
        let (base, seen) = mock(vec![(
            "/api/me.json",
            r#"{"kind":"t2","data":{"name":"bob"}}"#,
        )]);
        let account =
            session_login_at(&base, "Cookie: reddit_session=s3cr3t", &Settings::default())
                .await
                .unwrap();
        assert_eq!(account.id, "session-bob");
        assert_eq!(
            account.kind,
            AccountKind::OldRedditSession {
                cookie: "reddit_session=s3cr3t".into()
            }
        );
        assert!(seen.lock().unwrap()[0].contains("reddit_session=s3cr3t"));
    }

    #[tokio::test]
    async fn session_login_rejects_logged_out_cookies() {
        let (base, _) = mock(vec![("/api/me.json", "{}")]);
        assert!(
            session_login_at(&base, "nope", &Settings::default())
                .await
                .is_err()
        );
        assert!(
            session_login_at(&base, "a\nb", &Settings::default())
                .await
                .is_err()
        );
    }
}
