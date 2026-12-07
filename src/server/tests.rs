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
