//! `reddttytui serve`: JSON API under `/api` and the embedded PWA at `/`.
//!
//! Loopback binds need no auth. Any other bind requires a bearer token
//! (`REDDTTYTUI_API_TOKEN`, or one generated once and saved in the config
//! directory). The OAuth callback is authorised by its single-use `state`.

mod assets;

pub use assets::set_footer;

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use axum::Json;
use axum::Router;
use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::accounts::login::{self, OAuthLogin};
use crate::accounts::{Account, AccountSummary};
use crate::config::Settings;
use crate::pairing::{self, PairedAccount};
use crate::providers::ContentProvider;
use crate::service::{FeedQuery, SearchQuery, Service};

const MAX_MEDIA_BYTES: usize = 25 * 1024 * 1024;
const LOGIN_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Debug)]
enum LoginStatus {
    Pending,
    Done(AccountSummary),
    Failed(String),
}

struct PendingLogin {
    login: OAuthLogin,
    status: LoginStatus,
    started: std::time::Instant,
}

/// Builds the provider for a paired account (swapped for a stub in tests).
pub type PairBuilder =
    Arc<dyn Fn(&PairedAccount, &Settings) -> Arc<dyn ContentProvider> + Send + Sync>;

pub struct ApiState {
    service: Arc<Service>,
    pair_builder: PairBuilder,
    token: Option<String>,
    /// This server's own OAuth callback URL (default redirect for the PWA).
    callback_url: String,
    logins: Mutex<HashMap<String, PendingLogin>>,
    http: reqwest::Client,
    /// Device pairing sessions (ciphertext only, in memory, ten minutes).
    pairing: crate::device_pair::Relay,
}

impl ApiState {
    pub fn new(service: Arc<Service>, token: Option<String>, callback_url: String) -> Arc<Self> {
        let http = reqwest::Client::builder()
            .user_agent(service.settings().reddit.user_agent.clone())
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("HTTP client");
        Arc::new(Self {
            service,
            pair_builder: Arc::new(|account, settings| account.provider(settings)),
            token,
            callback_url,
            logins: Mutex::new(HashMap::new()),
            http,
            pairing: crate::device_pair::Relay::default(),
        })
    }

    /// Replace how paired accounts become providers (tests).
    pub fn with_pair_builder(self: Arc<Self>, builder: PairBuilder) -> Arc<Self> {
        let mut this = Arc::try_unwrap(self).unwrap_or_else(|_| panic!("ApiState is shared"));
        this.pair_builder = builder;
        Arc::new(this)
    }

    fn logins(&self) -> std::sync::MutexGuard<'_, HashMap<String, PendingLogin>> {
        let mut guard = self.logins.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, p| p.started.elapsed() < LOGIN_TTL);
        guard
    }
}

/// JSON error with a status code.
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(error: anyhow::Error) -> Self {
        let message = format!("{error:#}");
        let lower = message.to_ascii_lowercase();
        let status = if lower.starts_with("no account") {
            StatusCode::NOT_FOUND
        } else if lower.starts_with("invalid")
            || lower.starts_with("unknown")
            || lower.contains("is empty")
            || lower.contains("does not support")
        {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::BAD_GATEWAY
        };
        Self(status, message)
    }
}

fn bad_request(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

type ApiResult<T> = Result<T, ApiError>;

/// Build the router (used by `serve` and by tests).
pub fn router(state: Arc<ApiState>) -> Router {
    if state.service.is_public() {
        return public_router(state);
    }
    let api = Router::new()
        .route("/health", get(health))
        .route("/source", get(source))
        .route("/accounts", get(list_accounts))
        .route("/accounts/active", post(set_active))
        .route("/accounts/{id}", delete(remove_account))
        .route("/login/oauth/begin", post(oauth_begin))
        .route("/login/oauth/finish", post(oauth_finish))
        .route("/login/oauth/status", get(oauth_status))
        .route("/login/oauth/callback", get(oauth_callback))
        .route("/login/session", post(session_login))
        .route("/login/redlib", post(redlib_login))
        .route("/login/demo", post(demo_login))
        .route("/feed", get(feed))
        .route("/post/{id}", get(get_post))
        .route("/comments/{id}", get(get_comments))
        .route("/more/{id}", get(get_more_comments))
        .route("/subreddit/{name}", get(get_subreddit))
        .route("/subscriptions", get(subscriptions))
        .route("/groups", get(discover_groups))
        .route("/groups/join", post(join_group))
        .merge(pair_routes())
        .route("/search", get(search))
        .route("/media", get(media))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "no such API route".into()) });
    Router::new()
        .nest("/api", api)
        .merge(assets::routes())
        .layer(middleware::from_fn_with_state(state.clone(), auth))
        .with_state(state)
}

// ---- device pairing -----------------------------------------------------------

fn pair_routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/pair/start", post(pair_start))
        .route("/pair/claim", post(pair_claim))
        .route("/pair/cli-poll", post(pair_cli_poll))
        .route("/pair/complete", post(pair_complete))
        .route("/pair/deny", post(pair_deny))
        .route("/pair/browser-poll", post(pair_browser_poll))
}

/// Pairing answers must never be cached by anything.
fn no_store(value: Value) -> Response {
    let mut response = Json(value).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Deserialize)]
struct DeviceCode {
    device_code: String,
}

#[derive(Deserialize)]
struct ClaimBody {
    user_code: String,
    browser_key: String,
}

#[derive(Deserialize)]
struct ClaimToken {
    claim_token: String,
}

#[derive(Deserialize)]
struct CompleteBody {
    device_code: String,
    #[serde(flatten)]
    sealed: crate::device_pair::Sealed,
}

async fn pair_start(State(state): State<Arc<ApiState>>) -> ApiResult<Response> {
    let started = state
        .pairing
        .start()
        .map_err(|e| ApiError(StatusCode::SERVICE_UNAVAILABLE, e.to_string()))?;
    Ok(no_store(json!(started)))
}

async fn pair_claim(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<ClaimBody>,
) -> ApiResult<Response> {
    let claimed = state
        .pairing
        .claim(&body.user_code, &body.browser_key)
        .map_err(|e| {
            let msg = e.to_string();
            let status = if msg.starts_with("too many") {
                StatusCode::TOO_MANY_REQUESTS
            } else if msg.starts_with("no pairing") {
                StatusCode::NOT_FOUND
            } else if msg.contains("already used") {
                StatusCode::CONFLICT
            } else {
                StatusCode::BAD_REQUEST
            };
            ApiError(status, msg)
        })?;
    Ok(no_store(json!(claimed)))
}

async fn pair_cli_poll(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<DeviceCode>,
) -> Response {
    no_store(json!(state.pairing.cli_poll(&body.device_code)))
}

async fn pair_complete(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<CompleteBody>,
) -> ApiResult<Response> {
    state
        .pairing
        .complete(&body.device_code, body.sealed)
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(no_store(json!({"ok": true})))
}

async fn pair_deny(State(state): State<Arc<ApiState>>, Json(body): Json<DeviceCode>) -> Response {
    state.pairing.deny(&body.device_code);
    no_store(json!({"ok": true}))
}

async fn pair_browser_poll(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<ClaimToken>,
) -> Response {
    no_store(json!(state.pairing.browser_poll(&body.claim_token)))
}

/// The public instance: browsing only. Account and login routes answer 403 so
/// a visitor's Reddit session never reaches this server.
fn public_router(state: Arc<ApiState>) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route("/source", get(source))
        .route("/accounts", get(|| async { Json(json!([])) }))
        .route("/feed", get(feed))
        .route("/post/{id}", get(get_post))
        .route("/comments/{id}", get(get_comments))
        .route("/more/{id}", get(get_more_comments))
        .route("/subreddit/{name}", get(get_subreddit))
        .route("/subscriptions", get(public_subscriptions))
        .route("/groups", get(discover_groups))
        .route("/search", get(search))
        .route("/media", get(media))
        .merge(pair_routes())
        .route("/accounts/{*rest}", axum::routing::any(public_disabled))
        .route("/login/{*rest}", axum::routing::any(public_disabled))
        .fallback(|| async { ApiError(StatusCode::NOT_FOUND, "no such API route".into()) });
    Router::new()
        .nest("/api", api)
        .merge(assets::routes())
        .layer(middleware::from_fn(public_headers))
        .with_state(state)
}

async fn public_disabled() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Accounts are disabled on the public instance. Install reddttytui (CLI, TUI or desktop) to sign in on your own machine.".into(),
    )
}

/// A paired account taken off the request by [`public_headers`]. It lives in
/// the request's extensions only, so it ends with the request.
#[derive(Clone)]
struct Paired(Arc<PairedAccount>);

/// Read routes that may use a paired account. Every other route ignores it.
fn pairable(path: &str) -> bool {
    path == "/api/feed"
        || path == "/api/subscriptions"
        || path == "/api/search"
        || path.starts_with("/api/post/")
        || path.starts_with("/api/comments/")
        || path.starts_with("/api/more/")
        || path.starts_with("/api/subreddit/")
}

/// The paired header is accepted only over HTTPS: behind the TLS proxy
/// (`X-Forwarded-Proto: https`) or on a loopback host for local testing.
fn secure_request(headers: &HeaderMap) -> bool {
    let forwarded_https = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("https"));
    let loopback_host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| url::Url::parse(&format!("http://{h}/")).ok())
        .and_then(|u| u.host_str().map(str::to_string))
        .is_some_and(|host| is_loopback(&host));
    forwarded_https || loopback_host
}

/// Personalised responses: never stored by the browser or any shared cache.
fn private(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.append(header::VARY, HeaderValue::from_static(pairing::HEADER));
    response
}

/// Public instance layer.
///
/// Takes the paired account header off every request, so nothing further in
/// (handlers, errors, any future logging) sees the raw value. On a read
/// route a valid one becomes a [`Paired`] extension and the response is
/// `private, no-store`; on any other route it is dropped unread. Without the
/// header the response keeps the short public caching that spares the
/// archive, plus `Vary` so a shared cache never answers a paired request
/// with it.
async fn public_headers(mut request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    let values: Vec<HeaderValue> = match request.headers_mut().entry(pairing::HEADER) {
        header::Entry::Occupied(entry) => entry.remove_entry_mult().1.collect(),
        header::Entry::Vacant(_) => Vec::new(),
    };
    if !values.is_empty() && pairable(&path) {
        let parsed = if values.len() != 1 {
            Err("send one paired account header, not several".to_string())
        } else if !secure_request(request.headers()) {
            Err("paired accounts are only accepted over HTTPS".to_string())
        } else {
            pairing::parse_header(values[0].as_bytes()).map_err(|e| e.to_string())
        };
        drop(values);
        return match parsed {
            Ok(account) => {
                request.extensions_mut().insert(Paired(Arc::new(account)));
                private(next.run(request).await)
            }
            Err(message) => private(ApiError(StatusCode::BAD_REQUEST, message).into_response()),
        };
    }
    drop(values);
    let api = path.starts_with("/api/");
    let cacheable =
        api && !path.starts_with("/api/health") && request.method() == axum::http::Method::GET;
    let mut response = next.run(request).await;
    if cacheable
        && response.status().is_success()
        && !response.headers().contains_key(header::CACHE_CONTROL)
    {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=60"),
        );
    }
    if api {
        response
            .headers_mut()
            .append(header::VARY, HeaderValue::from_static(pairing::HEADER));
    }
    response
}

/// The service a read handler uses: the shared one, or for a paired request
/// on the public instance a view built for this request alone.
struct Reader(Arc<Service>);

impl FromRequestParts<Arc<ApiState>> for Reader {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<ApiState>,
    ) -> Result<Self, Self::Rejection> {
        match parts.extensions.remove::<Paired>() {
            Some(Paired(account)) if state.service.is_public() => {
                let provider = (state.pair_builder)(&account, state.service.settings());
                Ok(Self(Arc::new(state.service.for_provider(provider))))
            }
            _ => Ok(Self(state.service.clone())),
        }
    }
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn request_token(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
    {
        return Some(value.trim().to_string());
    }
    // `<img src>` cannot send headers, so the media proxy also accepts ?token=.
    query.and_then(|q| {
        url::form_urlencoded::parse(q.as_bytes())
            .find(|(k, _)| k == "token")
            .map(|(_, v)| v.into_owned())
    })
}

async fn auth(State(state): State<Arc<ApiState>>, request: Request, next: Next) -> Response {
    let Some(expected) = &state.token else {
        return next.run(request).await;
    };
    let path = request.uri().path();
    let open =
        !path.starts_with("/api/") || path == "/api/health" || path == "/api/login/oauth/callback";
    if open {
        return next.run(request).await;
    }
    match request_token(request.headers(), request.uri().query()) {
        Some(token) if constant_time_eq(&token, expected) => next.run(request).await,
        _ => ApiError(
            StatusCode::UNAUTHORIZED,
            "missing or wrong bearer token (open the URL printed by `reddttytui serve`)".into(),
        )
        .into_response(),
    }
}

async fn health(State(state): State<Arc<ApiState>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "name": "reddttytui",
        "version": env!("CARGO_PKG_VERSION"),
        "auth": state.token.is_some(),
        "public": state.service.is_public(),
    }))
}

async fn subscriptions(State(state): State<Arc<ApiState>>) -> ApiResult<Json<Value>> {
    let subs = state.service.subscriptions().await?;
    Ok(Json(json!({ "subscriptions": subs })))
}

/// Public instance: the paired account's subscriptions, built for this
/// request alone; without a paired account there are none.
async fn public_subscriptions(
    State(state): State<Arc<ApiState>>,
    paired: Option<axum::Extension<Paired>>,
) -> ApiResult<Json<Value>> {
    let Some(axum::Extension(Paired(account))) = paired else {
        return Ok(Json(json!({ "subscriptions": [] })));
    };
    let provider = (state.pair_builder)(&account, state.service.settings());
    let subs = provider
        .subscriptions()
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(json!({ "subscriptions": subs })))
}

#[derive(serde::Deserialize)]
struct GroupsParams {
    #[serde(default)]
    q: String,
    #[serde(default)]
    limit: Option<u32>,
}

/// pit.world groups to join: suggestions, or matches for `q`.
async fn discover_groups(
    State(state): State<Arc<ApiState>>,
    Query(p): Query<GroupsParams>,
) -> ApiResult<Json<Value>> {
    let groups = state.service.discover_groups(&p.q, p.limit).await?;
    Ok(Json(json!({ "groups": groups })))
}

#[derive(serde::Deserialize)]
struct JoinBody {
    name: String,
    #[serde(default = "yes")]
    on: bool,
}

fn yes() -> bool {
    true
}

async fn join_group(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<JoinBody>,
) -> ApiResult<Json<Value>> {
    state.service.join_group(&body.name, body.on).await?;
    Ok(Json(json!({ "group": body.name, "joined": body.on })))
}

async fn source(State(state): State<Arc<ApiState>>) -> Json<Value> {
    Json(json!(state.service.info()))
}

async fn list_accounts(State(state): State<Arc<ApiState>>) -> Json<Value> {
    Json(json!({"accounts": state.service.accounts(), "source": state.service.info()}))
}

#[derive(Deserialize)]
struct IdBody {
    id: String,
}

async fn set_active(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<IdBody>,
) -> ApiResult<Json<Value>> {
    let active = state.service.switch(&body.id)?;
    Ok(Json(
        json!({"active": active, "source": state.service.info()}),
    ))
}

async fn remove_account(
    State(state): State<Arc<ApiState>>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.service.remove(&id)?;
    Ok(Json(
        json!({"removed": id, "accounts": state.service.accounts()}),
    ))
}

#[derive(Deserialize)]
struct BeginBody {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
    #[serde(default)]
    redirect_uri: Option<String>,
}

async fn oauth_begin(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<BeginBody>,
) -> ApiResult<Json<Value>> {
    if body.client_id.trim().is_empty() {
        return Err(bad_request("client_id is required"));
    }
    let redirect = body
        .redirect_uri
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .unwrap_or(&state.callback_url)
        .to_string();
    let flow = login::oauth_begin(
        &body.client_id,
        body.client_secret.as_deref(),
        Some(&redirect),
    );
    let ours = redirect == state.callback_url;
    // A redirect to another loopback port (the CLI default 65010) gets a
    // background listener so the browser flow still completes on its own.
    let mode = if ours {
        "callback"
    } else if url::Url::parse(&redirect)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| matches!(h, "127.0.0.1" | "localhost" | "[::1]"))
        })
        .unwrap_or(false)
    {
        let st = state.clone();
        let listener_flow = flow.clone();
        tokio::spawn(async move {
            let result = login::oauth_wait_localhost(&listener_flow, LOGIN_TTL).await;
            if let Ok(code) = result {
                let _ = complete_login(&st, &listener_flow.state, &code).await;
            }
        });
        "listener"
    } else {
        "paste"
    };
    let reply = json!({
        "authorize_url": flow.authorize_url,
        "state": flow.state,
        "redirect_uri": flow.redirect_uri,
        "mode": mode,
    });
    state.logins().insert(
        flow.state.clone(),
        PendingLogin {
            login: flow,
            status: LoginStatus::Pending,
            started: std::time::Instant::now(),
        },
    );
    Ok(Json(reply))
}

/// Finish a pending login; records the outcome for status polling.
async fn complete_login(
    state: &Arc<ApiState>,
    flow_state: &str,
    code: &str,
) -> Result<AccountSummary, String> {
    let flow = {
        let logins = state.logins();
        match logins.get(flow_state) {
            Some(p) if matches!(p.status, LoginStatus::Pending) => p.login.clone(),
            Some(_) => return Err("this login already finished".into()),
            None => return Err("unknown or expired login; start again".into()),
        }
    };
    let outcome = match login::oauth_finish(&flow, code, state.service.settings()).await {
        Ok(account) => state.service.add(account).map_err(|e| format!("{e:#}")),
        Err(error) => Err(format!("{error:#}")),
    };
    if let Some(pending) = state.logins().get_mut(flow_state) {
        pending.status = match &outcome {
            Ok(summary) => LoginStatus::Done(summary.clone()),
            Err(error) => LoginStatus::Failed(error.clone()),
        };
    }
    outcome
}

#[derive(Deserialize)]
struct FinishBody {
    state: String,
    code: String,
}

async fn oauth_finish(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<FinishBody>,
) -> ApiResult<Json<Value>> {
    let account = complete_login(&state, &body.state, &body.code)
        .await
        .map_err(bad_request)?;
    Ok(Json(json!({"active": account})))
}

#[derive(Deserialize)]
struct StateQuery {
    state: String,
}

async fn oauth_status(
    State(state): State<Arc<ApiState>>,
    Query(q): Query<StateQuery>,
) -> ApiResult<Json<Value>> {
    let logins = state.logins();
    let pending = logins
        .get(&q.state)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "unknown or expired login".into()))?;
    Ok(Json(match &pending.status {
        LoginStatus::Pending => json!({"status": "pending"}),
        LoginStatus::Done(account) => json!({"status": "done", "account": account}),
        LoginStatus::Failed(error) => json!({"status": "error", "error": error}),
    }))
}

#[derive(Deserialize)]
struct CallbackQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

async fn oauth_callback(
    State(state): State<Arc<ApiState>>,
    Query(q): Query<CallbackQuery>,
) -> Redirect {
    let fail = |message: &str| {
        let encoded: String = url::form_urlencoded::byte_serialize(message.as_bytes()).collect();
        Redirect::to(&format!("/#/accounts?login_error={encoded}"))
    };
    if let Some(error) = q.error {
        return fail(&format!("Reddit returned: {error}"));
    }
    let (Some(flow_state), Some(code)) = (q.state, q.code) else {
        return fail("the redirect had no code");
    };
    match complete_login(&state, &flow_state, &code).await {
        Ok(_) => Redirect::to("/#/accounts?login=ok"),
        Err(error) => fail(&error),
    }
}

#[derive(Deserialize)]
struct CookieBody {
    cookie: String,
}

async fn session_login(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<CookieBody>,
) -> ApiResult<Json<Value>> {
    let account = login::session_login(&body.cookie, state.service.settings())
        .await
        .map_err(|e| bad_request(format!("{e:#}")))?;
    let active = state.service.add(account)?;
    Ok(Json(json!({"active": active})))
}

#[derive(Deserialize)]
struct RedlibBody {
    instance: String,
}

async fn redlib_login(
    State(state): State<Arc<ApiState>>,
    Json(body): Json<RedlibBody>,
) -> ApiResult<Json<Value>> {
    let account = Account::redlib(&body.instance).map_err(|e| bad_request(format!("{e:#}")))?;
    let active = state.service.add(account)?;
    Ok(Json(json!({"active": active})))
}

async fn demo_login(State(state): State<Arc<ApiState>>) -> ApiResult<Json<Value>> {
    let active = state.service.add(Account::demo())?;
    Ok(Json(json!({"active": active})))
}

#[derive(Deserialize, Default)]
struct FeedParams {
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    t: Option<String>,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn feed(Reader(service): Reader, Query(p): Query<FeedParams>) -> ApiResult<Json<Value>> {
    let page = service
        .feed(FeedQuery {
            sub: p.sub,
            sort: p.sort,
            time: p.t,
            after: p.after,
            limit: p.limit,
        })
        .await?;
    Ok(Json(json!(page)))
}

async fn get_post(Reader(service): Reader, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(service.post(&id).await?)))
}

#[derive(Deserialize)]
struct SortParams {
    #[serde(default)]
    sort: Option<String>,
}

async fn get_comments(
    Reader(service): Reader,
    Path(id): Path<String>,
    Query(p): Query<SortParams>,
) -> ApiResult<Json<Value>> {
    let comments = service.comments(&id, p.sort.as_deref()).await?;
    Ok(Json(json!({"post_id": id, "comments": comments})))
}

#[derive(Deserialize)]
struct MoreParams {
    children: String,
    #[serde(default)]
    sort: Option<String>,
}

/// The comments behind a "load more" stub (`children` is its comma-separated
/// id list). The public archive has whole trees, so it has no stubs to load.
async fn get_more_comments(
    Reader(service): Reader,
    Path(id): Path<String>,
    Query(p): Query<MoreParams>,
) -> ApiResult<Json<Value>> {
    let children = [p.children];
    let comments = service
        .more_comments(&id, &children, p.sort.as_deref())
        .await?;
    Ok(Json(json!({"post_id": id, "comments": comments})))
}

async fn get_subreddit(
    Reader(service): Reader,
    Path(name): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(json!(service.subreddit(&name).await?)))
}

#[derive(Deserialize)]
struct SearchParams {
    q: String,
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    sort: Option<String>,
    #[serde(default)]
    t: Option<String>,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

async fn search(Reader(service): Reader, Query(p): Query<SearchParams>) -> ApiResult<Json<Value>> {
    let page = service
        .search(SearchQuery {
            query: p.q,
            sub: p.sub,
            sort: p.sort,
            time: p.t,
            after: p.after,
            limit: p.limit,
        })
        .await?;
    Ok(Json(json!(page)))
}

/// Hosts the media proxy will fetch from.
pub fn media_host_allowed(host: &str, extra: &[String]) -> bool {
    let host = host.to_ascii_lowercase();
    const SUFFIXES: &[&str] = &[
        "redd.it",
        "reddit.com",
        "redditmedia.com",
        "redditstatic.com",
        "imgur.com",
    ];
    SUFFIXES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
        || extra.iter().any(|e| e.eq_ignore_ascii_case(&host))
}

#[derive(Deserialize)]
struct MediaParams {
    url: String,
}

async fn media(
    State(state): State<Arc<ApiState>>,
    Query(p): Query<MediaParams>,
) -> ApiResult<Response> {
    if let Some(bytes) = crate::providers::demo::demo_image(&p.url) {
        return Ok(image_response("image/png", bytes.to_vec()));
    }
    let extra = state.service.redlib_hosts();
    let mut target = url::Url::parse(&p.url).map_err(|_| bad_request("invalid media URL"))?;
    for _ in 0..4 {
        let host = target.host_str().unwrap_or_default().to_string();
        let scheme_ok = target.scheme() == "https"
            || (target.scheme() == "http" && extra.iter().any(|e| e.eq_ignore_ascii_case(&host)));
        if !scheme_ok || !media_host_allowed(&host, &extra) {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                format!("media host `{host}` is not allowed"),
            ));
        }
        let response = state
            .http
            .get(target.clone())
            .header(header::ACCEPT, "image/avif,image/webp,image/*;q=0.9")
            .send()
            .await
            .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("media fetch failed: {e}")))?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    ApiError(StatusCode::BAD_GATEWAY, "redirect without location".into())
                })?;
            target = target
                .join(location)
                .map_err(|_| ApiError(StatusCode::BAD_GATEWAY, "bad redirect".into()))?;
            continue;
        }
        if !response.status().is_success() {
            return Err(ApiError(
                StatusCode::BAD_GATEWAY,
                format!("media host returned HTTP {}", response.status()),
            ));
        }
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        // Images only; SVG is refused because it can carry script.
        if !content_type.starts_with("image/") || content_type.contains("svg") {
            return Err(ApiError(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                format!("not an image (`{content_type}`)"),
            ));
        }
        let mut response = response;
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e.to_string()))?
        {
            if bytes.len() + chunk.len() > MAX_MEDIA_BYTES {
                return Err(ApiError(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "image too large".into(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(image_response(&content_type, bytes));
    }
    Err(ApiError(
        StatusCode::BAD_GATEWAY,
        "too many redirects".into(),
    ))
}

fn image_response(content_type: &str, bytes: Vec<u8>) -> Response {
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400, immutable"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'"),
    );
    response
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_matches(|c| c == '[' || c == ']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Token for non-loopback binds: env, saved file, or a new one saved 0600.
fn api_token() -> Result<(String, &'static str)> {
    if let Ok(token) = std::env::var("REDDTTYTUI_API_TOKEN")
        && !token.trim().is_empty()
    {
        return Ok((token.trim().to_string(), "REDDTTYTUI_API_TOKEN"));
    }
    let path = crate::config::Settings::config_dir().join("api-token");
    if let Ok(token) = std::fs::read_to_string(&path)
        && !token.trim().is_empty()
    {
        return Ok((token.trim().to_string(), "saved"));
    }
    let token = login::random_token(24);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options
        .open(&path)
        .and_then(|mut f| f.write_all(token.as_bytes()))
        .with_context(|| format!("could not save {}", path.display()))?;
    Ok((token, "new"))
}

pub async fn serve(service: Arc<Service>, host: &str, port: u16) -> Result<()> {
    let loopback = is_loopback(host);
    // The public instance has nothing to protect: it is read-only by router.
    let token = if loopback || service.is_public() {
        None
    } else {
        let (token, origin) = api_token()?;
        match origin {
            "new" => eprintln!(
                "Non-loopback bind: API token generated and saved in the config directory (shown once):\n  {token}"
            ),
            "saved" => eprintln!(
                "Non-loopback bind: using the saved API token (config directory, api-token)."
            ),
            _ => eprintln!("Non-loopback bind: using REDDTTYTUI_API_TOKEN."),
        }
        Some(token)
    };
    let bind_host = if host.eq_ignore_ascii_case("localhost") {
        "127.0.0.1"
    } else {
        host.trim_matches(|c| c == '[' || c == ']')
    };
    let ip: IpAddr = bind_host
        .parse()
        .with_context(|| format!("invalid --host `{host}` (use an IP address)"))?;
    let listener = tokio::net::TcpListener::bind(SocketAddr::new(ip, port))
        .await
        .with_context(|| format!("could not listen on {host}:{port}"))?;
    let addr = listener.local_addr()?;
    let url_host = match addr.ip() {
        IpAddr::V6(v6) => format!("[{v6}]"),
        IpAddr::V4(v4) if v4.is_unspecified() => "127.0.0.1".into(),
        IpAddr::V4(v4) => v4.to_string(),
    };
    let base = format!("http://{url_host}:{}", addr.port());
    let callback = format!("{base}/api/login/oauth/callback");
    let info = service.info();
    eprintln!(
        "ReddTTYtui {} · {}",
        env!("CARGO_PKG_VERSION"),
        info.account.display
    );
    match &token {
        Some(t) => eprintln!("Open {base}/#token={t}"),
        None => eprintln!("Open {base}/"),
    }
    eprintln!("API: {base}/api/health · OAuth redirect URI for this server: {callback}");
    let state = ApiState::new(service, token, callback);
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .context("server stopped")
}

#[cfg(test)]
mod tests;
