//! Shared HTTP transport for HTML providers.

use std::time::Duration;

use reqwest::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HeaderValue, RETRY_AFTER};
use url::Url;

use crate::error::ProviderError;

const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;
/// Error pages are only used to classify a failure, so keep their excerpt
/// small and independently bounded even when the server streams forever.
const MAX_ERROR_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug)]
pub struct HtmlClientConfig {
    pub base_url: String,
    pub user_agent: String,
    /// Explicit opt-in from configuration. When false, every fetch fails with
    /// an explanatory error instead of touching the network.
    pub allow_network: bool,
    pub timeout: Duration,
    /// Optional `Cookie` header value (a signed-in Old Reddit session). Sent
    /// only to the configured origin and never logged.
    pub cookie: Option<String>,
}

impl HtmlClientConfig {
    pub fn new(base_url: impl Into<String>, user_agent: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            user_agent: user_agent.into(),
            allow_network: false,
            timeout: Duration::from_secs(20),
            cookie: None,
        }
    }
}

/// Normalise user input into a `Cookie` header value.
///
/// Accepts a bare `reddit_session` value, a `name=value; other=value` cookie
/// string, or a pasted `Cookie: ...` header line. Control characters are
/// rejected so the value can never smuggle a second header.
pub fn normalize_cookie(raw: &str) -> Result<String, ProviderError> {
    let mut value = raw.trim();
    if value.len() >= 7 && value[..7].eq_ignore_ascii_case("cookie:") {
        value = value[7..].trim();
    }
    if value.is_empty() {
        return Err(ProviderError::InvalidInput("the cookie is empty".into()));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(ProviderError::InvalidInput(
            "the cookie contains control characters or line breaks".into(),
        ));
    }
    let header = if value.contains('=') {
        value
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("; ")
    } else {
        format!("reddit_session={value}")
    };
    HeaderValue::from_str(&header).map_err(|_| {
        ProviderError::InvalidInput("the cookie is not a valid header value".into())
    })?;
    Ok(header)
}

/// Build a sensitive header value so it is redacted from debug output.
pub(crate) fn cookie_header(cookie: &str) -> Result<HeaderValue, ProviderError> {
    let mut value = HeaderValue::from_str(&normalize_cookie(cookie)?).map_err(|_| {
        ProviderError::InvalidInput("the cookie is not a valid header value".into())
    })?;
    value.set_sensitive(true);
    Ok(value)
}

pub struct HtmlClient {
    base: Url,
    http: reqwest::Client,
    allow_network: bool,
    cookie: Option<HeaderValue>,
}

impl HtmlClient {
    pub fn new(config: &HtmlClientConfig) -> Result<Self, ProviderError> {
        let base = Url::parse(
            &crate::config::settings::validate_html_base(&config.base_url)
                .map_err(ProviderError::InvalidInput)?,
        )
        .map_err(|e| ProviderError::InvalidInput(format!("invalid source URL: {e}")))?;
        // The client is constructible even with the network disabled so the
        // app can report a precise "network access is disabled" error. Every
        // fetch goes through `ensure_allowed`.
        let http = reqwest::Client::builder()
            .user_agent(config.user_agent.clone())
            .timeout(config.timeout)
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                // Do not follow a redirect to a different host. This prevents a
                // compromised instance from bouncing a request to an internal
                // address or an unrelated site.
                if attempt.previous().len() >= 3 {
                    return attempt.stop();
                }
                let same_host = match (attempt.url().host_str(), attempt.previous().last()) {
                    (Some(host), Some(previous)) => {
                        previous.scheme() == attempt.url().scheme()
                            && previous
                                .host_str()
                                .is_some_and(|p| p.eq_ignore_ascii_case(host))
                            && previous.port_or_known_default()
                                == attempt.url().port_or_known_default()
                    }
                    (Some(_), None) => true,
                    _ => false,
                };
                if same_host {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            }))
            .build()
            .map_err(|e| ProviderError::Network(format!("could not create HTTP client: {e}")))?;
        let cookie = match config.cookie.as_deref() {
            Some(raw) => Some(cookie_header(raw)?),
            None => None,
        };
        Ok(Self {
            base,
            http,
            allow_network: config.allow_network,
            cookie,
        })
    }

    pub fn base(&self) -> &Url {
        &self.base
    }

    /// True when requests carry a signed-in session cookie.
    pub fn has_session(&self) -> bool {
        self.cookie.is_some()
    }

    pub fn ensure_allowed(&self) -> Result<(), ProviderError> {
        if self.allow_network {
            Ok(())
        } else {
            Err(ProviderError::Disabled(
                "HTML network access is disabled. Set provider.html.allow_network = true only after confirming the source's terms and permissions.".into(),
            ))
        }
    }

    pub fn same_origin(&self, url: &Url) -> bool {
        url.scheme() == self.base.scheme()
            && url.host_str().is_some_and(|host| {
                self.base
                    .host_str()
                    .is_some_and(|base| base.eq_ignore_ascii_case(host))
            })
            && url.port_or_known_default() == self.base.port_or_known_default()
    }

    pub async fn fetch(&self, url: &Url) -> Result<FetchedPage, ProviderError> {
        self.ensure_allowed()?;
        if url.scheme() != "http" && url.scheme() != "https" {
            return Err(ProviderError::InvalidInput(
                "only http(s) URLs are supported".into(),
            ));
        }
        if !self.same_origin(url) {
            return Err(ProviderError::InvalidInput(
                "refusing to fetch a URL outside the configured source origin".into(),
            ));
        }

        let mut request = self
            .http
            .get(url.clone())
            .header(ACCEPT, "text/html,application/xhtml+xml;q=0.9,*/*;q=0.1");
        if let Some(cookie) = &self.cookie {
            request = request.header(COOKIE, cookie.clone());
        }
        let response = request.send().await.map_err(map_reqwest_error)?;

        let status = response.status();
        if !status.is_success() {
            let retry = response
                .headers()
                .get(RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(parse_retry_after);
            let raw_body = String::from_utf8_lossy(
                &read_bounded(response, MAX_ERROR_BYTES)
                    .await
                    .unwrap_or_default(),
            )
            .into_owned();
            let lower_body = raw_body.to_ascii_lowercase();
            let body = super::parser::plain_text(&raw_body, 240);
            let page_blocked = lower_body.contains("reddit blocked this request")
                || lower_body.contains("access denied")
                || lower_body.contains("captcha")
                || lower_body.contains("verify you are human");
            if page_blocked {
                return Err(ProviderError::Forbidden(format!(
                    "the source reported an access block instead of content: {body}"
                )));
            }
            if lower_body.contains("too many requests") || lower_body.contains("rate limit") {
                return Err(ProviderError::RateLimited { retry_after: retry });
            }
            if status == reqwest::StatusCode::UNAUTHORIZED {
                return Err(ProviderError::LoginRequired(if self.cookie.is_some() {
                    "the source rejected the saved session cookie. Log in again with `reddttytui login session`."
                        .into()
                } else {
                    "the source rejected the request as unauthenticated. Add a session account with `reddttytui login session`."
                        .into()
                }));
            }
            if status == reqwest::StatusCode::FORBIDDEN {
                return Err(ProviderError::Forbidden(
                    "the source denied access. ReddTTYtui does not bypass access controls or rotate identities."
                        .into(),
                ));
            }
            return Err(ProviderError::from_status(status.as_u16(), &body, retry));
        }

        if let Some(length) = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<usize>().ok())
            && length > MAX_HTML_BYTES
        {
            return Err(ProviderError::Parse(format!(
                "HTML response is too large ({length} bytes; limit {MAX_HTML_BYTES})"
            )));
        }

        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if content_type.is_empty() {
            return Err(ProviderError::Parse(
                "the source did not declare a content-type; expected text/html".into(),
            ));
        }
        if !content_type.starts_with("text/html")
            && !content_type.starts_with("application/xhtml+xml")
        {
            return Err(ProviderError::Parse(format!(
                "expected an HTML response, got content-type `{content_type}`"
            )));
        }

        let final_url = response.url().clone();
        if !self.same_origin(&final_url) {
            return Err(ProviderError::InvalidInput(
                "the source redirected outside its configured origin".into(),
            ));
        }
        let bytes = read_bounded(response, MAX_HTML_BYTES).await?;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if body.trim().is_empty() {
            return Err(ProviderError::Parse(
                "the source returned an empty response".into(),
            ));
        }
        Ok(FetchedPage {
            url: final_url,
            body,
        })
    }
}

pub struct FetchedPage {
    pub url: Url,
    pub body: String,
}

impl HtmlClient {
    /// A same-origin JSON request with the session cookie: `GET` when `form`
    /// is `None`, else a form `POST`. Only for a signed-in session.
    pub async fn session_json(
        &self,
        path: &str,
        form: Option<&[(&str, String)]>,
        modhash: Option<&str>,
    ) -> Result<serde_json::Value, ProviderError> {
        self.ensure_allowed()?;
        let Some(cookie) = &self.cookie else {
            return Err(ProviderError::LoginRequired(
                "posting and commenting need a signed-in session account (press L).".into(),
            ));
        };
        let url = self
            .base
            .join(path)
            .map_err(|e| ProviderError::InvalidInput(e.to_string()))?;
        if !self.same_origin(&url) {
            return Err(ProviderError::InvalidInput(
                "refusing to send to a URL outside the configured source origin".into(),
            ));
        }
        let origin = self.base.origin().ascii_serialization();
        let mut request = match form {
            // Cookie-authenticated writes are CSRF-checked: send the same
            // Origin/Referer a browser on this site would.
            Some(form) => self
                .http
                .post(url)
                .form(form)
                .header("Origin", origin.clone())
                .header("Referer", format!("{origin}/")),
            None => self.http.get(url),
        }
        .header(ACCEPT, "application/json")
        .header(COOKIE, cookie.clone());
        if let Some(modhash) = modhash {
            request = request.header("X-Modhash", modhash);
        }
        let response = request.send().await.map_err(map_reqwest_error)?;
        let status = response.status();
        let bytes = read_bounded(response, MAX_HTML_BYTES).await?;
        let body = String::from_utf8_lossy(&bytes).into_owned();
        if !status.is_success() {
            return Err(match status.as_u16() {
                401 => ProviderError::LoginRequired(
                    "the source rejected the saved session cookie. Log in again with `reddttytui login session`.".into(),
                ),
                403 => ProviderError::Forbidden(format!(
                    "Reddit refused {path} for this session ({}). A fresh `reddit_session` cookie may help: `reddttytui login session`.",
                    super::parser::plain_text(&body, 160)
                )),
                429 => ProviderError::RateLimited { retry_after: None },
                code => ProviderError::from_status(
                    code,
                    &super::parser::plain_text(&body, 240),
                    None,
                ),
            });
        }
        serde_json::from_str(&body).map_err(|_| {
            ProviderError::Parse(format!(
                "expected JSON from {path}, got: {}",
                super::parser::plain_text(&body, 120)
            ))
        })
    }
}

/// Read a response body chunk-by-chunk and abort as soon as `limit` is
/// exceeded. Checking `Content-Length` alone is not enough: a chunked response
/// can omit it and still stream an unbounded amount of data.
async fn read_bounded(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, ProviderError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(map_reqwest_error)? {
        if bytes.len().saturating_add(chunk.len()) > limit {
            return Err(ProviderError::Parse(format!(
                "HTML response is too large (limit {limit} bytes)"
            )));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Parse `Retry-After` as either delay-seconds or an HTTP-date. Malformed
/// values are ignored rather than treated as an indefinite wait.
fn parse_retry_after(value: &str) -> Option<u64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds.min(86_400));
    }
    let date = chrono::DateTime::parse_from_rfc2822(value).ok()?;
    let seconds = (date.with_timezone(&chrono::Utc) - chrono::Utc::now())
        .num_seconds()
        .max(0) as u64;
    Some(seconds.min(86_400))
}

fn map_reqwest_error(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout(20)
    } else if error.is_connect() || error.is_request() || error.is_body() {
        ProviderError::Network(error.to_string())
    } else if error.is_redirect() {
        ProviderError::Network("the source redirected outside its configured origin".into())
    } else {
        ProviderError::Network(error.to_string())
    }
}

#[cfg(test)]
mod cookie_tests {
    use super::*;

    #[test]
    fn bare_value_becomes_reddit_session() {
        assert_eq!(
            normalize_cookie("  abc123  ").unwrap(),
            "reddit_session=abc123"
        );
    }

    #[test]
    fn cookie_strings_and_header_lines_are_normalised() {
        assert_eq!(
            normalize_cookie("Cookie: reddit_session=abc;  token_v2=x ;").unwrap(),
            "reddit_session=abc; token_v2=x"
        );
        assert_eq!(
            normalize_cookie("reddit_session=abc").unwrap(),
            "reddit_session=abc"
        );
    }

    #[test]
    fn header_injection_and_empty_values_are_rejected() {
        assert!(normalize_cookie("abc\r\nX-Evil: 1").is_err());
        assert!(normalize_cookie("   ").is_err());
        assert!(normalize_cookie("Cookie:").is_err());
    }

    #[test]
    fn cookie_header_is_marked_sensitive() {
        let value = cookie_header("abc").unwrap();
        assert!(value.is_sensitive());
        let mut config = HtmlClientConfig::new("https://old.reddit.com", "reddttytui-test");
        config.cookie = Some("abc".into());
        let client = HtmlClient::new(&config).unwrap();
        assert!(client.has_session());
    }
}

#[cfg(test)]
mod retry_after_tests {
    use super::parse_retry_after;

    #[test]
    fn parses_seconds_and_http_dates() {
        assert_eq!(parse_retry_after("17"), Some(17));
        assert_eq!(parse_retry_after(" 0 "), Some(0));
        let future = (chrono::Utc::now() + chrono::Duration::seconds(30)).to_rfc2822();
        let parsed = parse_retry_after(&future).expect("http date");
        assert!((25..=31).contains(&parsed), "{parsed}");
    }

    #[test]
    fn malformed_values_are_ignored_and_delays_are_bounded() {
        assert_eq!(parse_retry_after("not-a-date"), None);
        assert_eq!(parse_retry_after("999999999"), Some(86_400));
    }
}
