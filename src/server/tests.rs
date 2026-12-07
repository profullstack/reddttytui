use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;

use super::*;
use crate::service::Service;

struct Fixture {
    _dir: tempfile::TempDir,
    app: Router,
}

fn fixture(token: Option<&str>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(Service::demo(&dir.path().join("accounts.toml")).unwrap());
    let state = ApiState::new(
        service,
        token.map(str::to_string),
        "http://127.0.0.1:8787/api/login/oauth/callback".into(),
    );
    Fixture {
        _dir: dir,
        app: router(state),
    }
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 32 * 1024 * 1024)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn get(path: &str) -> Request<Body> {
    Request::get(path).body(Body::empty()).unwrap()
}

fn post_json(path: &str, body: Value) -> Request<Body> {
    Request::post(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn health_and_feed_post_comments_against_demo() {
    let f = fixture(None);
    let (status, health) = send(&f.app, get("/api/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["ok"], true);
    assert_eq!(health["auth"], false);

    let (status, feed) = send(&f.app, get("/api/feed?limit=5")).await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let posts = feed["posts"].as_array().unwrap();
    assert!(!posts.is_empty());
    let id = posts[0]["id"].as_str().unwrap().to_string();

    let (status, post) = send(&f.app, get(&format!("/api/post/{id}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(post["id"], id.as_str());

    let (status, comments) = send(&f.app, get(&format!("/api/comments/{id}?sort=new"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(comments["comments"].is_array());

    let (status, search) = send(&f.app, get("/api/search?q=rust")).await;
    assert_eq!(status, StatusCode::OK, "{search}");

    let sub = posts[0]["subreddit"].as_str().unwrap().to_string();
    let (status, about) = send(&f.app, get(&format!("/api/subreddit/{sub}"))).await;
    assert_eq!(status, StatusCode::OK, "{about}");

    let (status, err) = send(&f.app, get("/api/feed?sort=bogus")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(err["error"].as_str().unwrap().contains("unknown sort"));

    let (status, _) = send(&f.app, get("/api/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The first "load more" stub in a comment tree.
fn first_more(comments: &Value) -> Option<Value> {
    for c in comments.as_array()? {
        if c["is_more"] == true {
            return Some(c.clone());
        }
        if let Some(found) = first_more(&c["replies"]) {
            return Some(found);
        }
    }
    None
}

#[tokio::test]
async fn load_more_comments_replaces_a_stub() {
    let f = fixture(None);
    let (status, tree) = send(&f.app, get("/api/comments/demo001")).await;
    assert_eq!(status, StatusCode::OK);
    let more = first_more(&tree["comments"]).expect("the demo post has a load-more stub");
    let children: Vec<&str> = more["more_children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(!children.is_empty());
    let path = format!("/api/more/demo001?children={}&sort=new", children.join(","));
    let (status, loaded) = send(&f.app, get(&path)).await;
    assert_eq!(status, StatusCode::OK, "{loaded}");
    assert_eq!(loaded["post_id"], "demo001");
    assert_eq!(loaded["comments"].as_array().unwrap().len(), children.len());

    for bad in [
        "/api/more/demo001?children=",
        "/api/more/demo001?children=a/b",
        "/api/more/demo001?children=a&sort=bogus",
        "/api/more/bad%20id?children=a",
    ] {
        let (status, err) = send(&f.app, get(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {err}");
    }
    let many = (0..101)
        .map(|i| format!("c{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let (status, _) = send(&f.app, get(&format!("/api/more/demo001?children={many}"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    // `children` is required.
    let (status, _) = send(&f.app, get("/api/more/demo001")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn accounts_add_switch_and_remove() {
    let f = fixture(None);
    let (_, list) = send(&f.app, get("/api/accounts")).await;
    assert_eq!(list["accounts"][0]["id"], "config");

    let (status, added) = send(&f.app, post_json("/api/login/demo", json!({}))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(added["active"]["id"], "demo");

    let (status, _) = send(
        &f.app,
        post_json(
            "/api/login/redlib",
            json!({"instance": "http://evil.example"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _) = send(
        &f.app,
        post_json("/api/accounts/active", json!({"id": "missing"})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, switched) = send(
        &f.app,
        post_json("/api/accounts/active", json!({"id": "config"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(switched["active"]["implicit"], true);

    let request = Request::delete("/api/accounts/demo")
        .body(Body::empty())
        .unwrap();
    let (status, removed) = send(&f.app, request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(removed["removed"], "demo");
}

#[tokio::test]
async fn oauth_begin_status_and_callback_validation() {
    let f = fixture(None);
    let (status, begun) = send(
        &f.app,
        post_json("/api/login/oauth/begin", json!({"client_id": "cid"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(begun["mode"], "callback");
    assert!(
        begun["authorize_url"]
            .as_str()
            .unwrap()
            .contains("client_id=cid")
    );
    let state = begun["state"].as_str().unwrap().to_string();

    let (status, pending) = send(
        &f.app,
        get(&format!("/api/login/oauth/status?state={state}")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pending["status"], "pending");

    // A forged state never reaches Reddit.
    let response = f
        .app
        .clone()
        .oneshot(get("/api/login/oauth/callback?state=forged&code=x"))
        .await
        .unwrap();
    assert!(response.status().is_redirection());
    let location = response.headers()[header::LOCATION].to_str().unwrap();
    assert!(location.contains("login_error"));

    let (status, _) = send(
        &f.app,
        post_json("/api/login/oauth/begin", json!({"client_id": " "})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, paste) = send(
        &f.app,
        post_json(
            "/api/login/oauth/begin",
            json!({"client_id": "cid", "redirect_uri": "https://example.com/cb"}),
        ),
    )
    .await;
    assert_eq!(paste["mode"], "paste");
}

#[tokio::test]
async fn media_proxy_serves_demo_images_and_blocks_other_hosts() {
    let f = fixture(None);
    let response = f
        .app
        .clone()
        .oneshot(get("/api/media?url=demo%3A%2F%2Fimg%2Faurora.png"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");

    let (status, _) = send(
        &f.app,
        get("/api/media?url=https%3A%2F%2Fevil.example%2Fx.png"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&f.app, get("/api/media?url=http%3A%2F%2Fi.redd.it%2Fx.png")).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "plain http to reddit is refused"
    );
    let (status, _) = send(
        &f.app,
        get("/api/media?url=https%3A%2F%2F169.254.169.254%2F"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    assert!(media_host_allowed("i.redd.it", &[]));
    assert!(media_host_allowed("preview.redd.it", &[]));
    assert!(media_host_allowed("i.imgur.com", &[]));
    assert!(!media_host_allowed("notreddit.com", &[]));
    assert!(!media_host_allowed("redd.it.evil.com", &[]));
    assert!(media_host_allowed(
        "redlib.example",
        &["redlib.example".into()]
    ));
}

#[tokio::test]
async fn pwa_shell_is_embedded() {
    let f = fixture(None);
    for (path, kind) in [
        ("/", "text/html"),
        ("/app.js", "text/javascript"),
        ("/core.js", "text/javascript"),
        ("/pair.js", "text/javascript"),
        ("/style.css", "text/css"),
        ("/sw.js", "text/javascript"),
        ("/manifest.webmanifest", "application/manifest+json"),
        ("/icon-192.png", "image/png"),
        ("/icon-512.png", "image/png"),
        ("/fonts/nerd-openicon.woff2", "font/woff2"),
    ] {
        let response = f.app.clone().oneshot(get(path)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let ct = response.headers()[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .to_string();
        assert!(ct.starts_with(kind), "{path}: {ct}");
        if path == "/" {
            assert!(
                response
                    .headers()
                    .contains_key(header::CONTENT_SECURITY_POLICY)
            );
        }
    }
    // The worker names its caches after this build, so a release replaces it.
    let response = f.app.clone().oneshot(get("/sw.js")).await.unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-cache");
    let sw = String::from_utf8(
        to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(!sw.contains("__BUILD__"));
    assert!(sw.contains(assets::build_id()));
    assert!(assets::build_id().starts_with(env!("CARGO_PKG_VERSION")));
    assert!(sw.contains("skipWaiting") && sw.contains("clients.claim"));
    let png = assets::icon_png(64);
    assert_eq!(&png[1..4], b"PNG");
}

#[tokio::test]
async fn token_is_required_off_loopback() {
    let f = fixture(Some("s3cret-token"));
    let (status, health) = send(&f.app, get("/api/health")).await;
    assert_eq!(status, StatusCode::OK, "health stays open for wrappers");
    assert_eq!(health["auth"], true);
    let (status, _) = send(&f.app, get("/api/feed")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(
        &f.app,
        Request::get("/api/feed")
            .header(header::AUTHORIZATION, "Bearer wrong")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = send(
        &f.app,
        Request::get("/api/feed?limit=2")
            .header(header::AUTHORIZATION, "Bearer s3cret-token")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let response = f
        .app
        .clone()
        .oneshot(get(
            "/api/media?url=demo%3A%2F%2Fimg%2Faurora.png&token=s3cret-token",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // The static shell loads without a token so the user can enter one.
    let response = f.app.clone().oneshot(get("/")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert!(is_loopback("127.0.0.1") && is_loopback("::1") && is_loopback("localhost"));
    assert!(!is_loopback("0.0.0.0") && !is_loopback("192.168.1.2"));
}

// ---- public instance ---------------------------------------------------------

fn public_app() -> Router {
    let service = Arc::new(Service::public(crate::config::Settings::default()).unwrap());
    router(ApiState::new(
        service,
        None,
        "http://127.0.0.1:8787/api/login/oauth/callback".into(),
    ))
}

fn request(method: &str, path: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn public_instance_reports_itself_and_refuses_every_account_route() {
    let app = public_app();
    let (status, health) = send(&app, get("/api/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["public"], json!(true));
    assert_eq!(health["auth"], json!(false));

    let (_, accounts) = send(&app, get("/api/accounts")).await;
    assert_eq!(accounts, json!([]));

    for (method, path, body) in [
        (
            "POST",
            "/api/login/session",
            json!({"cookie": "reddit_session=abc"}),
        ),
        ("POST", "/api/login/oauth/begin", json!({"client_id": "x"})),
        (
            "POST",
            "/api/login/redlib",
            json!({"instance": "https://redlib.example"}),
        ),
        ("POST", "/api/login/demo", json!({})),
        ("POST", "/api/accounts/active", json!({"id": "demo"})),
        ("DELETE", "/api/accounts/demo", json!({})),
        ("GET", "/api/login/oauth/callback?state=s&code=c", json!({})),
    ] {
        let (status, value) = send(&app, request(method, path, body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path} -> {value}");
        assert!(
            value["error"]
                .as_str()
                .unwrap_or("")
                .contains("public instance")
        );
    }
}

#[tokio::test]
async fn public_service_refuses_account_changes_directly() {
    let service = Service::public(crate::config::Settings::default()).unwrap();
    assert!(service.is_public());
    assert!(service.switch("demo").is_err());
    assert!(service.add(crate::accounts::Account::demo()).is_err());
    assert!(service.remove("demo").is_err());
    assert!(service.info().public);
}

// ---- paired accounts on the public instance -------------------------------------

use crate::models::{Comment, CommentSort, FeedPage, FeedRequest, Post, Subreddit};
use crate::pairing::{self, PairedAccount};
use crate::providers::{ContentProvider, ProviderCapabilities};

/// Demo data with every feed title prefixed by whose account served it, so a
/// test can tell the archive (plain demo) from a paired request.
struct Marked {
    who: String,
    inner: crate::providers::demo::DemoProvider,
}

#[async_trait::async_trait]
impl ContentProvider for Marked {
    fn name(&self) -> &'static str {
        "Marked"
    }
    fn is_demo(&self) -> bool {
        true
    }
    fn capabilities(&self) -> ProviderCapabilities {
        self.inner.capabilities()
    }
    async fn get_feed(
        &self,
        request: FeedRequest,
    ) -> Result<FeedPage, crate::error::ProviderError> {
        let mut page = self.inner.get_feed(request).await?;
        for post in &mut page.posts {
            post.title = format!("{}: {}", self.who, post.title);
        }
        Ok(page)
    }
    async fn get_post(&self, id: &str) -> Result<Post, crate::error::ProviderError> {
        self.inner.get_post(id).await
    }
    async fn get_comments(
        &self,
        id: &str,
        sort: CommentSort,
    ) -> Result<Vec<Comment>, crate::error::ProviderError> {
        self.inner.get_comments(id, sort).await
    }
    async fn get_subreddit(&self, name: &str) -> Result<Subreddit, crate::error::ProviderError> {
        self.inner.get_subreddit(name).await
    }
    async fn get_more_comments(
        &self,
        id: &str,
        children: &[String],
        sort: CommentSort,
    ) -> Result<Vec<Comment>, crate::error::ProviderError> {
        self.inner.get_more_comments(id, children, sort).await
    }
    async fn subscriptions(&self) -> Result<Vec<String>, crate::error::ProviderError> {
        Ok(vec![format!("{}_subs", self.who), "rust".into()])
    }
}

struct PairedFixture {
    _dir: tempfile::TempDir,
    app: Router,
    built: Arc<std::sync::atomic::AtomicUsize>,
}

/// A public instance whose archive is demo data and whose paired accounts
/// are served by [`Marked`] (no network in tests).
fn paired_app() -> PairedFixture {
    let dir = tempfile::tempdir().unwrap();
    let archive: Arc<dyn ContentProvider> =
        Arc::new(crate::providers::demo::DemoProvider::new(dir.path()));
    let service = Arc::new(Service::public_with(
        crate::config::Settings::default(),
        archive,
    ));
    let built = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = built.clone();
    let cache = dir.path().to_path_buf();
    let builder: PairBuilder = Arc::new(move |account, _settings| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Arc::new(Marked {
            who: account.username.clone().unwrap_or_default(),
            inner: crate::providers::demo::DemoProvider::new(&cache),
        })
    });
    let state =
        ApiState::new(service, None, "http://127.0.0.1:8821/cb".into()).with_pair_builder(builder);
    PairedFixture {
        _dir: dir,
        app: router(state),
        built,
    }
}

fn alice() -> PairedAccount {
    PairedAccount {
        v: 1,
        kind: "session".into(),
        label: None,
        username: Some("alice".into()),
        cookie: Some("reddit_session=alice-secret-cookie-0123456789".into()),
        client_id: None,
        client_secret: None,
        refresh_token: None,
    }
}

fn paired_get(path: &str, value: &str) -> Request<Body> {
    Request::get(path)
        .header(pairing::HEADER, value)
        .header("x-forwarded-proto", "https")
        .body(Body::empty())
        .unwrap()
}

fn titles(feed: &Value) -> Vec<String> {
    feed["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["title"].as_str().unwrap().to_string())
        .collect()
}

fn built(f: &PairedFixture) -> usize {
    f.built.load(std::sync::atomic::Ordering::SeqCst)
}

#[tokio::test]
async fn header_absent_keeps_public_behaviour() {
    let f = paired_app();
    let response = f
        .app
        .clone()
        .oneshot(get("/api/feed?sort=new&limit=3"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=60",
        "anonymous archive pages keep their short public caching"
    );
    assert_eq!(response.headers()[header::VARY], pairing::HEADER);
    let bytes = to_bytes(response.into_body(), 1 << 22).await.unwrap();
    let feed: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(!titles(&feed).is_empty());
    assert!(titles(&feed).iter().all(|t| !t.starts_with("alice:")));
    assert_eq!(built(&f), 0);
    // Account routes stay refused and health is unchanged.
    let (status, _) = send(
        &f.app,
        request("POST", "/api/login/session", json!({"cookie": "x"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, health) = send(&f.app, get("/api/health")).await;
    assert_eq!(health["public"], json!(true));
    assert_eq!(health["auth"], json!(false));
}

#[tokio::test]
async fn paired_requests_are_personal_and_never_cacheable() {
    let f = paired_app();
    let value = alice().to_header();
    for path in [
        "/api/feed?sort=new&limit=3",
        "/api/search?q=rust",
        "/api/subreddit/rust",
        "/api/more/demo001?children=demo001_more_0",
    ] {
        let response = f
            .app
            .clone()
            .oneshot(paired_get(path, &value))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store",
            "{path}"
        );
        assert!(
            response
                .headers()
                .get_all(header::VARY)
                .iter()
                .any(|v| v == pairing::HEADER)
        );
    }
    let (status, feed) = send(&f.app, paired_get("/api/feed?sort=new&limit=3", &value)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!titles(&feed).is_empty());
    assert!(titles(&feed).iter().all(|t| t.starts_with("alice: ")));
    // The next anonymous request is not served from alice's view.
    let (_, anon) = send(&f.app, get("/api/feed?sort=new&limit=3")).await;
    assert!(titles(&anon).iter().all(|t| !t.starts_with("alice:")));
    // Errors on a paired request are private too.
    let response = f
        .app
        .clone()
        .oneshot(paired_get("/api/feed?sort=bogus", &value))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
}

#[tokio::test]
async fn bad_or_insecure_headers_are_refused() {
    let f = paired_app();
    let enc = |v: Value| {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    for value in [
        "not base64 !!".to_string(),
        enc(json!({"v": 1, "kind": "redlib", "instance": "https://evil.example"})),
        enc(json!({"v": 1, "kind": "demo"})),
        enc(json!({"v": 1, "kind": "session"})),
        "A".repeat(pairing::MAX_HEADER_BYTES + 1),
    ] {
        let (status, body) = send(&f.app, paired_get("/api/feed", &value)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        assert!(body["error"].as_str().unwrap().contains("paired account"));
    }
    // Plain HTTP from a non-loopback host: refused.
    let insecure = Request::get("/api/feed")
        .header(pairing::HEADER, alice().to_header())
        .header(header::HOST, "reddttytui.example")
        .body(Body::empty())
        .unwrap();
    let (status, body) = send(&f.app, insecure).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].as_str().unwrap().contains("HTTPS"));
    // Two values: refused.
    let twice = Request::get("/api/feed")
        .header(pairing::HEADER, alice().to_header())
        .header(pairing::HEADER, alice().to_header())
        .header("x-forwarded-proto", "https")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, twice).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(built(&f), 0, "no provider is built for a refused header");
    // Loopback (local testing) is allowed over plain HTTP.
    let local = Request::get("/api/feed?sort=new&limit=2")
        .header(pairing::HEADER, alice().to_header())
        .header(header::HOST, "127.0.0.1:8821")
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&f.app, local).await.0, StatusCode::OK);
    assert_eq!(built(&f), 1);
}

#[tokio::test]
async fn status_routes_ignore_the_header() {
    let f = paired_app();
    let (_, plain) = send(&f.app, get("/api/health")).await;
    let (_, plain_source) = send(&f.app, get("/api/source")).await;
    for value in [alice().to_header(), "garbage".to_string()] {
        let (status, health) = send(&f.app, paired_get("/api/health", &value)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(health, plain);
        let (status, source) = send(&f.app, paired_get("/api/source", &value)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(source, plain_source);
        let (_, accounts) = send(&f.app, paired_get("/api/accounts", &value)).await;
        assert_eq!(accounts, json!([]));
    }
    assert_eq!(built(&f), 0);
}

#[derive(Clone, Default)]
struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn the_header_never_reaches_the_logs() {
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::info!("capture works");

    let f = paired_app();
    let account = alice();
    let value = account.to_header();
    let (status, _) = send(&f.app, paired_get("/api/feed?sort=new&limit=2", &value)).await;
    assert_eq!(status, StatusCode::OK);
    let mut bad = alice();
    bad.cookie = Some("reddit_session=alice-secret-cookie-0123456789\nX: y".into());
    let bad_value = {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bad.to_json())
    };
    let (status, body) = send(&f.app, paired_get("/api/feed", &bad_value)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(!body.to_string().contains("alice-secret"));
    // The real providers log nothing about the credential when built.
    let settings = crate::config::Settings::default();
    let _ = account.provider(&settings);
    let oauth = PairedAccount {
        kind: "oauth".into(),
        cookie: None,
        client_id: Some("client-id-secret-1234".into()),
        refresh_token: Some("refresh-secret-5678".into()),
        ..alice()
    };
    let _ = oauth.provider(&settings);

    let logs = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(logs.contains("capture works"), "the capture is live");
    for secret in [
        "alice-secret-cookie",
        value.as_str(),
        &value[..24],
        bad_value.as_str(),
        "client-id-secret",
        "refresh-secret",
    ] {
        assert!(!logs.contains(secret), "a log line leaked a credential");
    }
}

// ---- device pairing routes -----------------------------------------------------

#[tokio::test]
async fn pair_short_link_redirects_with_only_a_valid_code() {
    let app = public_app();
    let response = app
        .clone()
        .oneshot(get("/pair?code=wdjb-mjht"))
        .await
        .unwrap();
    assert!(response.status().is_redirection());
    assert_eq!(
        response.headers()[header::LOCATION],
        "/#/pair?code=WDJB-MJHT"
    );
    let response = app
        .clone()
        .oneshot(get("/pair?code=%3Cscript%3E"))
        .await
        .unwrap();
    assert_eq!(response.headers()[header::LOCATION], "/#/pair");
}

#[tokio::test]
async fn pair_start_and_claim_are_never_cached() {
    let app = public_app();
    let response = app
        .clone()
        .oneshot(request("POST", "/api/pair/start", json!({})))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(response.into_body(), 1 << 16).await.unwrap();
    let started: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(started["user_code"].as_str().unwrap().len(), 9);

    let (status, value) = send(
        &app,
        request(
            "POST",
            "/api/pair/claim",
            json!({"user_code": "BCDF-GHJK", "browser_key": "AAAA"}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{value}");
    let (_, poll) = send(
        &app,
        request("POST", "/api/pair/cli-poll", json!({"device_code": "nope"})),
    )
    .await;
    assert_eq!(poll["status"], "expired");
}

#[tokio::test]
async fn public_subscriptions_come_from_the_paired_account_only() {
    let f = paired_app();
    let (status, anon) = send(&f.app, get("/api/subscriptions")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(anon["subscriptions"], json!([]));

    let header = alice().to_header();
    let response = f
        .app
        .clone()
        .oneshot(paired_get("/api/subscriptions", &header))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cache = response.headers()[header::CACHE_CONTROL]
        .to_str()
        .unwrap()
        .to_string();
    assert!(cache.contains("no-store"), "{cache}");
    let bytes = to_bytes(response.into_body(), 1 << 16).await.unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["subscriptions"], json!(["alice_subs", "rust"]));
}
