//! The embedded PWA: vanilla HTML/CSS/JS compiled into the binary.

use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use super::ApiState;

const INDEX: &str = include_str!("assets/index.html");
const APP_JS: &str = include_str!("assets/app.js");
const CORE_JS: &str = include_str!("assets/core.js");
const PAIR_JS: &str = include_str!("assets/pair.js");
const STYLE: &str = include_str!("assets/style.css");
const SW: &str = include_str!("assets/sw.js");
const MANIFEST: &str = include_str!("assets/manifest.webmanifest");
const ICON_SVG: &str = include_str!("assets/icon.svg");
const NERD_FONT: &[u8] = include_bytes!("assets/nerd-openicon.woff2");

const CSP: &str = "default-src 'self'; img-src 'self' data: blob:; style-src 'self' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com https://raw.githubusercontent.com; script-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self'; object-src 'none'";

/// The public instance's footer fragment (Profullstack webring row, then the
/// pit.world footer), rendered at deploy and injected before `</body>`.
static FOOTER: OnceLock<String> = OnceLock::new();

/// The footers bring an inline `<style>`, badge images and a newsletter form
/// that posts to pit.world, so the public page relaxes exactly those.
const PUBLIC_CSP: &str = "default-src 'self'; img-src 'self' data: blob: https:; style-src 'self' 'unsafe-inline' https://fonts.googleapis.com; font-src 'self' https://fonts.gstatic.com https://raw.githubusercontent.com; script-src 'self'; connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; form-action 'self' https://pit.world https://*.pit.world; object-src 'none'";

pub fn set_footer(html: String) {
    let _ = FOOTER.set(html);
}

/// Short hash of this build's app files and version. It names the service
/// worker's caches, so each release installs a new worker that drops the
/// old caches instead of serving a stale shell.
pub fn build_id() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        // FNV-1a, 64-bit: stable across builds and platforms, no dependency.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for part in [
            env!("CARGO_PKG_VERSION"),
            INDEX,
            APP_JS,
            CORE_JS,
            PAIR_JS,
            STYLE,
            SW,
            MANIFEST,
        ] {
            for byte in part.bytes().chain([0xff]) {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
        }
        format!("{}-{hash:016x}", env!("CARGO_PKG_VERSION"))
    })
}

fn service_worker() -> String {
    SW.replacen("__BUILD__", build_id(), 1)
}

fn asset(content_type: &'static str, body: impl IntoResponse, cache: &'static str) -> Response {
    let mut response = body.into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn index() -> Response {
    let (body, csp) = match FOOTER.get() {
        Some(footer) => (
            INDEX.replacen(
                "</body>",
                &format!("<div class=\"site-foot\">{footer}</div>\n</body>"),
                1,
            ),
            PUBLIC_CSP,
        ),
        None => (INDEX.to_string(), CSP),
    };
    let mut response = asset("text/html; charset=utf-8", body, "no-cache");
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(csp),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// Square app icon drawn at runtime (no build step): dark tile, orange
/// speech bubble, terminal prompt.
pub fn icon_png(size: u32) -> Vec<u8> {
    let mut img = image::RgbaImage::new(size, size);
    let s = size as f32;
    let bg = image::Rgba([11, 11, 15, 255]);
    let orange = image::Rgba([255, 92, 20, 255]);
    let ink = image::Rgba([11, 11, 15, 255]);
    let seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt()
    };
    for (x, y, pixel) in img.enumerate_pixels_mut() {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        *pixel = bg;
        // Rounded bubble inside the maskable safe zone (centre 80%).
        let (l, t, r, b, rad) = (0.2 * s, 0.24 * s, 0.8 * s, 0.7 * s, 0.09 * s);
        let cx = px.clamp(l + rad, r - rad);
        let cy = py.clamp(t + rad, b - rad);
        let in_body = (px - cx).powi(2) + (py - cy).powi(2) <= rad * rad;
        // Tail at the bottom left.
        let in_tail =
            py >= b - 1.0 && py <= 0.8 * s && px >= 0.3 * s && px <= 0.3 * s + (0.8 * s - py) * 0.9;
        if in_body || in_tail {
            *pixel = orange;
        }
        // Prompt: `>` chevron and an underscore cursor.
        let w = 0.045 * s;
        let chevron = seg(px, py, 0.32 * s, 0.37 * s, 0.43 * s, 0.47 * s).min(seg(
            px,
            py,
            0.43 * s,
            0.47 * s,
            0.32 * s,
            0.57 * s,
        ));
        let cursor = seg(px, py, 0.5 * s, 0.57 * s, 0.66 * s, 0.57 * s);
        if (in_body) && (chevron <= w || cursor <= w) {
            *pixel = ink;
        }
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("PNG encode");
    out.into_inner()
}

fn cached_icon(size: u32) -> &'static [u8] {
    static SMALL: OnceLock<Vec<u8>> = OnceLock::new();
    static LARGE: OnceLock<Vec<u8>> = OnceLock::new();
    if size <= 192 {
        SMALL.get_or_init(|| icon_png(192))
    } else {
        LARGE.get_or_init(|| icon_png(512))
    }
}

/// `/pair?code=XXXX-XXXX` -> the app's pairing screen with the code filled
/// in. Only a well-formed code survives the trip.
async fn pair_redirect(axum::extract::RawQuery(query): axum::extract::RawQuery) -> Response {
    let code = query
        .as_deref()
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("code=")))
        .and_then(crate::device_pair::normalize_user_code);
    let target = match code {
        Some(code) => format!("/#/pair?code={code}"),
        None => "/#/pair".to_string(),
    };
    axum::response::Redirect::to(&target).into_response()
}

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        // The short link `reddttytui pair` prints: reddttytui.pwa.pit.world/pair
        .route("/pair", get(pair_redirect))
        .route(
            "/app.js",
            get(|| async { asset("text/javascript; charset=utf-8", APP_JS, "no-cache") }),
        )
        .route(
            "/core.js",
            get(|| async { asset("text/javascript; charset=utf-8", CORE_JS, "no-cache") }),
        )
        .route(
            "/pair.js",
            get(|| async { asset("text/javascript; charset=utf-8", PAIR_JS, "no-cache") }),
        )
        .route(
            "/style.css",
            get(|| async { asset("text/css; charset=utf-8", STYLE, "no-cache") }),
        )
        .route(
            "/sw.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    service_worker(),
                    "no-cache",
                )
            }),
        )
        .route(
            "/manifest.webmanifest",
            get(|| async { asset("application/manifest+json", MANIFEST, "no-cache") }),
        )
        .route(
            "/icon.svg",
            get(|| async { asset("image/svg+xml", ICON_SVG, "public, max-age=86400") }),
        )
        .route(
            "/icon-192.png",
            get(|| async { asset("image/png", cached_icon(192), "public, max-age=86400") }),
        )
        .route(
            "/icon-512.png",
            get(|| async { asset("image/png", cached_icon(512), "public, max-age=86400") }),
        )
        .route(
            "/fonts/nerd-openicon.woff2",
            get(|| async {
                asset(
                    "font/woff2",
                    NERD_FONT,
                    "public, max-age=31536000, immutable",
                )
            }),
        )
}
