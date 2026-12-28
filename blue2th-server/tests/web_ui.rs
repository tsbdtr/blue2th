// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser frontend at `/` (`--web-ui`, #161), over the public router with
//! the page mounted on a temporary bundle.
//!
//! The router is built store-free, never through `app()`: that one loads the
//! operator's real API token.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use axum::{
    body::Body,
    http::{header, HeaderMap, Request, StatusCode},
    Router,
};
use blue2th_proto::HealthStatus;
use blue2th_server::{auth::AuthStore, spotify_auth::SpotifyAuth, web_ui, ROUTES};
use tower::ServiceExt as _; // for `oneshot`

/// The API token of these tests, in memory only.
const TOKEN: &str = "test-api-token";

/// A sample address to fill the `{addr}` path parameter with.
const ADDR: &str = "AA:BB:CC:DD:EE:FF";

/// The `index.html` of a release build, byte for byte: `dx` 0.7.10, rustc
/// 1.98.1, local bundle of 2026-10-22.
const INDEX: &[u8] = include_bytes!("fixtures/web_bundle/index.html");

/// File names of that same bundle.
const JS: &str = "blue2th-frontend-dxh796af1a4f6644a8e.js";
const WASM: &str = "blue2th-frontend_bg-dxhbcb533d78849df29.wasm";
const SVG: &str = "bluetooth-dxhb077ec45403a5b9c.svg";
const CSS: &str = "tailwind-dxh1d9637b865d99f5.css";

/// What Firefox and Chrome send over HTTPS.
const BROWSER_ENCODINGS: &str = "gzip, deflate, br, zstd";

const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const NO_CACHE: &str = "no-cache";

/// The content of the file lying beside the served directory.
const SECRET: &str = "this file is outside the bundle";

/// The plain content of the asset `name`, distinct per file.
fn plain(name: &str) -> Vec<u8> {
    format!("plain bytes of {name}").into_bytes()
}

/// The content of `name`'s `.br`. Not real brotli: the server hands the file
/// over as it is.
fn brotli(name: &str) -> Vec<u8> {
    format!("brotli bytes of {name}").into_bytes()
}

/// A bundle on disk, removed when dropped.
///
/// `web/` holds a release bundle (each file under `assets/` with its `.br`)
/// plus what a debug one adds: `wasm/app.wasm`, with no hash and no `.br`.
/// `assetsx/a.js` only looks like an asset, and `secret` lies beside `web/`.
struct Bundle(PathBuf);

impl Bundle {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("blue2th-web-ui-{name}-{}", std::process::id()));
        // A leftover from an interrupted run would be reused otherwise.
        let _ = std::fs::remove_dir_all(&root);
        let bundle = Self(root);
        bundle.write("index.html", INDEX);
        for name in [JS, WASM, SVG, CSS] {
            bundle.write(&format!("assets/{name}"), &plain(name));
            bundle.write(&format!("assets/{name}.br"), &brotli(name));
        }
        bundle.write("wasm/app.wasm", &plain("app.wasm"));
        bundle.write("assetsx/a.js", &plain("a.js"));
        let written = std::fs::write(bundle.0.join("secret"), SECRET);
        assert!(written.is_ok(), "write the secret: {written:?}");
        bundle
    }

    fn dir(&self) -> PathBuf {
        self.0.join("web")
    }

    fn write(&self, relative: &str, content: &[u8]) {
        let path = self.dir().join(relative);
        let written = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, content));
        assert!(written.is_ok(), "write {}: {written:?}", path.display());
    }

    fn remove(&self, relative: &str) {
        let removed = std::fs::remove_file(self.dir().join(relative));
        assert!(removed.is_ok(), "remove {relative}: {removed:?}");
    }

    /// The backend's router with the page mounted over this bundle.
    fn router(&self) -> Router {
        with_page(&self.dir())
    }
}

impl Drop for Bundle {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The router without the page: store-free, detached from any audio graph.
fn without_page() -> Router {
    blue2th_server::app_with_auth_store(
        SpotifyAuth::with_config(None, "blue2th://spotify-callback".to_string()),
        AuthStore::with_token(TOKEN),
    )
}

fn with_page(dir: &Path) -> Router {
    web_ui::mount(without_page(), dir)
}

/// An answer, its body read.
#[derive(Debug)]
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    /// The value of header `name`, `None` when absent.
    fn header(&self, name: header::HeaderName) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    fn is_index(&self) -> bool {
        self.body == INDEX
    }
}

/// Send one request through a fresh copy of `router`.
async fn send(router: &Router, method: &str, uri: &str, headers: &[(&str, &str)]) -> Answer {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::empty());
    assert!(request.is_ok(), "{method} {uri:?} must be well formed");
    // Cloned: `oneshot` consumes the router, whose clones share their state.
    let Ok(response) = router.clone().oneshot(request.unwrap_or_default()).await;
    let (parts, body) = response.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await;
    assert!(body.is_ok(), "{method} {uri}: {:?}", body.err());
    let body = body.unwrap_or_default();
    Answer {
        status: parts.status,
        headers: parts.headers,
        body: body.to_vec(),
    }
}

async fn get(router: &Router, uri: &str) -> Answer {
    send(router, "GET", uri, &[]).await
}

/// The page is mounted: `/` answers `index.html`. The control of every test
/// asserting what the page does *not* do, which a router without a page would
/// satisfy.
async fn assert_page_is_mounted(router: &Router) {
    let answer = get(router, "/").await;
    assert_eq!(answer.status, StatusCode::OK, "GET / must answer the page");
    assert!(answer.is_index(), "GET / must answer index.html");
}

/// The headers every page answer carries: `cache`, and the framing refusal.
fn assert_page_headers(answer: &Answer, cache: &str, what: &str) {
    assert_eq!(
        answer.header(header::CACHE_CONTROL),
        Some(cache),
        "{what}: Cache-Control"
    );
    assert_eq!(
        answer.header(header::CONTENT_SECURITY_POLICY),
        Some("frame-ancestors 'none'"),
        "{what}: Content-Security-Policy"
    );
}

fn assert_no_page_headers(answer: &Answer, what: &str) {
    assert_eq!(answer.header(header::CACHE_CONTROL), None, "{what}");
    assert_eq!(
        answer.header(header::CONTENT_SECURITY_POLICY),
        None,
        "{what}"
    );
}

// ---- Routing ----

// Criterion: without the page, `/`, `/settings` and `/assets/x.js` are 404.
// The same paths with the page mounted answer 200, so the 404s are the missing
// mount's and not the paths'.
#[tokio::test]
async fn test_paths_of_the_page_are_not_found_without_it() {
    let bundle = Bundle::new("without");
    let (bare, page) = (without_page(), bundle.router());
    for uri in ["/", "/settings", &format!("/assets/{JS}")] {
        assert_eq!(get(&bare, uri).await.status, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(get(&page, uri).await.status, StatusCode::OK, "{uri}");
    }
}

// Criterion: `GET /` answers 200, `text/html`, the bytes of `index.html`, with
// `no-cache`.
#[tokio::test]
async fn test_root_answers_index_html() {
    let bundle = Bundle::new("root");
    let answer = get(&bundle.router(), "/").await;
    assert_eq!(answer.status, StatusCode::OK);
    assert!(answer.is_index());
    let content_type = answer.header(header::CONTENT_TYPE).unwrap_or_default();
    assert!(content_type.starts_with("text/html"), "{content_type:?}");
    assert_page_headers(&answer, NO_CACHE, "/");
}

// Criterion: an unknown path whose last segment has no dot answers 200 with
// `index.html` and `no-cache`. Near-misses, each accepted by the rule and
// refused by a coarser one: `/apiary` and `/api-docs` (a guard written
// `starts_with("/api")`), `/v1.2/settings` (a dot anywhere in the path),
// `/settings?file=a.js` (a dot in the query), `/assetsx` (a guard written
// `starts_with("/assets")`), and `/wasm`, a directory of the bundle, which a
// static file service redirects to `/wasm/`.
#[tokio::test]
async fn test_client_side_routes_answer_index_html() {
    let bundle = Bundle::new("client-routes");
    let router = bundle.router();
    for uri in [
        "/settings",
        "/settings/",
        "/a/b/c",
        "/v1.2/settings",
        "/settings?file=a.js",
        "/apiary",
        "/api-docs",
        "/assetsx",
        "/wasm",
        "/wasm/",
    ] {
        let answer = get(&router, uri).await;
        assert_eq!(answer.status, StatusCode::OK, "{uri}");
        assert!(answer.is_index(), "{uri} must answer index.html");
        let content_type = answer.header(header::CONTENT_TYPE).unwrap_or_default();
        assert!(
            content_type.starts_with("text/html"),
            "{uri}: {content_type:?}"
        );
        assert_page_headers(&answer, NO_CACHE, uri);
    }
}

// Criterion: `HEAD` answers the same status and headers as `GET`, with an
// empty body — on the page, a client-side route, an asset (plain and `.br`)
// and a 404.
#[tokio::test]
async fn test_head_answers_the_headers_of_get_without_a_body() {
    let bundle = Bundle::new("head");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    let wasm = format!("/assets/{WASM}");
    for (uri, encodings) in [
        ("/", ""),
        ("/settings", ""),
        (wasm.as_str(), ""),
        (wasm.as_str(), "br"),
        ("/assets/missing.js", ""),
    ] {
        let headers = [("accept-encoding", encodings)];
        let get = send(&router, "GET", uri, &headers).await;
        let head = send(&router, "HEAD", uri, &headers).await;
        assert_eq!(head.status, get.status, "{uri}");
        assert_eq!(head.headers, get.headers, "{uri} {encodings:?}");
        assert!(head.body.is_empty(), "{uri}: {:?}", head.body);
    }
}

// Criterion: a path with a dot that names no file, and anything under
// `/assets/` that names no file, is a 404 with `no-cache` and never
// `index.html`. Near-misses: `/assets/missing`, `/assets` and `/assets/`, with
// no dot, which the client-side route rule alone answers with the page; and
// `/assets/missing.js`, which a cache rule on the prefix alone keeps a year.
#[tokio::test]
async fn test_missing_files_are_not_found_and_never_cached() {
    let bundle = Bundle::new("missing");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    for uri in [
        "/favicon.ico",
        "/assets/missing.js",
        "/assets",
        "/assets/",
        "/assets/missing",
        "/assets/deeper/missing",
        "/wasm/missing.wasm",
    ] {
        let answer = get(&router, uri).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{uri}");
        assert!(!answer.is_index(), "{uri} must not answer index.html");
        assert_page_headers(&answer, NO_CACHE, uri);
    }
}

// Criterion: under `/api` the answer is the API's 404, with and without a
// token, whatever the page: never `index.html`, and neither of the page's
// headers. Near-misses: `/api` and `/api/`, with no segment after the prefix,
// which only the prefix itself keeps from being client-side routes; the POST
// is a 404 as without the page, not the page's 405.
#[tokio::test]
async fn test_unknown_paths_under_api_never_answer_the_page() {
    let bundle = Bundle::new("api");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    let bearer = format!("Bearer {TOKEN}");
    for uri in ["/api", "/api/", "/api/nope", "/api/devices/nope/deeper"] {
        for headers in [&[][..], &[("authorization", bearer.as_str())][..]] {
            for method in ["GET", "POST"] {
                let what = format!("{method} {uri} {headers:?}");
                let answer = send(&router, method, uri, headers).await;
                assert_eq!(answer.status, StatusCode::NOT_FOUND, "{what}");
                assert!(!answer.is_index(), "{what}");
                assert_no_page_headers(&answer, &what);
            }
        }
    }
}

// Criterion: with the page mounted, `GET /health` still answers its JSON, a
// guarded route still answers with the token, and neither gains a page header.
#[tokio::test]
async fn test_health_and_the_api_are_unchanged_by_the_page() {
    let bundle = Bundle::new("health");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;

    let health = get(&router, "/health").await;
    assert_eq!(health.status, StatusCode::OK);
    let parsed: HealthStatus = serde_json::from_slice(&health.body).expect("HealthStatus JSON");
    assert!(parsed.auth_required);
    assert_no_page_headers(&health, "/health");

    let bearer = format!("Bearer {TOKEN}");
    let targets = send(
        &router,
        "GET",
        "/api/targets",
        &[("authorization", bearer.as_str())],
    )
    .await;
    assert_eq!(targets.status, StatusCode::OK);
    assert_no_page_headers(&targets, "/api/targets");
}

// Criterion: every guarded entry of `ROUTES` still answers 401 without a token
// with the page mounted, and without a page header.
#[tokio::test]
async fn test_every_guarded_route_still_needs_a_token_with_the_page() {
    let bundle = Bundle::new("guarded");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    let guarded: Vec<_> = ROUTES.iter().filter(|spec| !spec.public).collect();
    assert!(!guarded.is_empty(), "no guarded route: nothing was checked");
    for spec in guarded {
        let uri = spec.full_path().replace("{addr}", ADDR);
        let answer = send(&router, spec.method, &uri, &[]).await;
        let what = format!("{} {uri}", spec.method);
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{what}");
        assert_no_page_headers(&answer, &what);
    }
}

// Criterion: any method but GET and HEAD on a page path is a 405 without the
// page — `POST /pair` too, the path pairing had before #166 — and carries the
// headers of every page answer.
#[tokio::test]
async fn test_other_methods_on_a_page_path_are_refused() {
    let bundle = Bundle::new("methods");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    let asset = format!("/assets/{JS}");
    for (method, uri) in [
        ("POST", "/"),
        ("POST", "/settings"),
        ("POST", "/pair"),
        ("PUT", "/settings"),
        ("DELETE", asset.as_str()),
    ] {
        let what = format!("{method} {uri}");
        let answer = send(&router, method, uri, &[]).await;
        assert_eq!(answer.status, StatusCode::METHOD_NOT_ALLOWED, "{what}");
        assert!(!answer.is_index(), "{what}");
        assert_page_headers(&answer, NO_CACHE, &what);
    }
}

// Criterion: the page and its files answer without a token, and a stale one
// does not lock them.
#[tokio::test]
async fn test_page_files_need_no_token() {
    let bundle = Bundle::new("no-token");
    let router = bundle.router();
    let assets = [JS, WASM, SVG, CSS].map(|name| (format!("/assets/{name}"), plain(name)));
    for (uri, content) in &assets {
        for headers in [&[][..], &[("authorization", "Bearer stale")][..]] {
            let answer = send(&router, "GET", uri, headers).await;
            assert_eq!(answer.status, StatusCode::OK, "{uri} {headers:?}");
            assert_eq!(&answer.body, content, "{uri} {headers:?}");
        }
    }
}

// Criterion: no request reads outside the directory. `secret` lies beside it,
// so joining any of these to the directory unchecked reads it. Nor is any of
// them an asset to keep for a year.
#[tokio::test]
async fn test_no_request_reads_outside_the_directory() {
    let bundle = Bundle::new("traversal");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    assert!(
        bundle.dir().join("../secret").exists(),
        "the near-miss must be reachable from the directory"
    );
    for uri in [
        "/../secret",
        "/%2e%2e/secret",
        "/..%2fsecret",
        "/assets/../../secret",
        "/assets/..%2f..%2fsecret",
        "/assets/%2e%2e/%2e%2e/secret",
    ] {
        let answer = get(&router, uri).await;
        let body = String::from_utf8_lossy(&answer.body);
        assert!(!body.contains(SECRET), "{uri} read the file beside web/");
        assert!(!answer.status.is_server_error(), "{uri}: {}", answer.status);
        assert_page_headers(&answer, NO_CACHE, uri);
    }
}

// Criterion (non-nominal): a file that disappears while the backend runs is a
// 404 from then on, `index.html` included, and the API is unaffected.
#[tokio::test]
async fn test_a_file_that_disappears_is_not_found() {
    let bundle = Bundle::new("disappears");
    let router = bundle.router();
    let asset = format!("/assets/{SVG}");
    assert_page_is_mounted(&router).await;
    assert_eq!(get(&router, &asset).await.status, StatusCode::OK);

    bundle.remove(&format!("assets/{SVG}"));
    bundle.remove("index.html");
    for uri in [asset.as_str(), "/", "/settings"] {
        let answer = get(&router, uri).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{uri}");
        assert_page_headers(&answer, NO_CACHE, uri);
    }
    assert_eq!(get(&router, "/health").await.status, StatusCode::OK);
}

// Criterion: a refused directory leaves the router exactly as without the flag,
// whether it is the default one or an explicit one. The served twins, over the
// same executable path, keep a function that never mounts from passing.
#[tokio::test]
async fn test_a_refused_directory_mounts_nothing() {
    let bundle = Bundle::new("refused");
    let exe = || Ok(bundle.0.join("blue2th-server"));
    let mounted = |requested: Option<&Path>| {
        web_ui::mount_if_servable(
            without_page(),
            requested,
            exe(),
            "https://192.168.1.10:4000",
        )
    };
    let dir = bundle.dir();
    assert_page_is_mounted(&mounted(None)).await;
    assert_page_is_mounted(&mounted(Some(&dir))).await;

    bundle.remove("index.html");
    for requested in [None, Some(dir.as_path())] {
        let router = mounted(requested);
        // The asset is still on disk: only an unmounted page answers 404.
        for uri in ["/", "/settings", &format!("/assets/{JS}")] {
            let what = format!("{requested:?} {uri}");
            let answer = get(&router, uri).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{what}");
            assert_no_page_headers(&answer, &what);
        }
        assert_eq!(get(&router, "/health").await.status, StatusCode::OK);
    }
}

// Guard ("the page never answers under the API"): a doubled leading slash, what
// a base URL ending in `/` produces, changes neither prefix. Near-miss: the
// first segment read as whatever follows the first `/`, empty here, so that
// both paths are client-side routes.
#[tokio::test]
async fn test_a_doubled_slash_does_not_hide_a_prefix() {
    let bundle = Bundle::new("doubled-slash");
    let router = bundle.router();
    assert_page_is_mounted(&router).await;
    for uri in ["//api/devices", "//assets/missing"] {
        let answer = get(&router, uri).await;
        assert_eq!(answer.status, StatusCode::NOT_FOUND, "{uri}");
        assert!(!answer.is_index(), "{uri} must not answer index.html");
    }
}

// ---- Compression and types ----

// Criterion: with `br` accepted and a `.br` present, the answer is the bytes of
// the `.br`, `Content-Encoding: br`, and the type of the original file —
// `application/wasm` for the `.wasm`.
#[tokio::test]
async fn test_br_files_are_served_when_accepted_with_the_original_type() {
    let bundle = Bundle::new("br");
    let router = bundle.router();
    for (name, content_type) in [
        (WASM, "application/wasm"),
        (JS, "text/javascript"),
        (CSS, "text/css"),
        (SVG, "image/svg+xml"),
    ] {
        for accepted in ["br", BROWSER_ENCODINGS] {
            let uri = format!("/assets/{name}");
            let answer = send(&router, "GET", &uri, &[("accept-encoding", accepted)]).await;
            assert_eq!(answer.status, StatusCode::OK, "{name} {accepted:?}");
            assert_eq!(answer.body, brotli(name), "{name} {accepted:?}");
            assert_eq!(
                answer.header(header::CONTENT_ENCODING),
                Some("br"),
                "{name} {accepted:?}"
            );
            let found = answer.header(header::CONTENT_TYPE).unwrap_or_default();
            assert_eq!(found.split(';').next(), Some(content_type), "{name}");
            assert_page_headers(&answer, IMMUTABLE, name);
        }
    }
}

// Criterion, guard ("the `.br` is only served when accepted"): without `br` in
// `Accept-Encoding` the plain bytes come back with no `Content-Encoding`.
// Near-misses: `gzip`, a present header that does not accept `br`; `br;q=0`,
// which names `br` to refuse it, so a search for `br` in the header fails.
#[tokio::test]
async fn test_plain_files_are_served_when_br_is_not_accepted() {
    let bundle = Bundle::new("no-br");
    let router = bundle.router();
    let uri = format!("/assets/{WASM}");
    for headers in [
        &[][..],
        &[("accept-encoding", "gzip")][..],
        &[("accept-encoding", "br;q=0")][..],
        &[("accept-encoding", "gzip, br;q=0")][..],
    ] {
        let answer = send(&router, "GET", &uri, headers).await;
        assert_eq!(answer.status, StatusCode::OK, "{headers:?}");
        assert_eq!(answer.body, plain(WASM), "{headers:?}");
        assert_eq!(answer.header(header::CONTENT_ENCODING), None, "{headers:?}");
        assert_eq!(
            answer.header(header::CONTENT_TYPE),
            Some("application/wasm"),
            "{headers:?}"
        );
    }
}

// Criterion (non-nominal: a debug bundle): with `br` accepted and no `.br`
// file, the plain bytes and no `Content-Encoding`. `index.html` never has a
// `.br` either.
#[tokio::test]
async fn test_plain_files_are_served_when_there_is_no_br_file() {
    let bundle = Bundle::new("br-absent");
    let router = bundle.router();
    let app_wasm = plain("app.wasm");
    for (uri, content, content_type) in [
        ("/wasm/app.wasm", app_wasm.as_slice(), "application/wasm"),
        ("/", INDEX, "text/html"),
        ("/settings", INDEX, "text/html"),
    ] {
        let headers = [("accept-encoding", BROWSER_ENCODINGS)];
        let answer = send(&router, "GET", uri, &headers).await;
        assert_eq!(answer.status, StatusCode::OK, "{uri}");
        assert_eq!(answer.body, content, "{uri}");
        assert_eq!(answer.header(header::CONTENT_ENCODING), None, "{uri}");
        let found = answer.header(header::CONTENT_TYPE).unwrap_or_default();
        assert_eq!(found.split(';').next(), Some(content_type), "{uri}");
    }
}

// Criterion: a `.wasm` answer carries `Vary: accept-encoding`, compressed or
// not, so that no cache hands a `.br` to a client that refuses it.
#[tokio::test]
async fn test_wasm_answers_vary_on_accept_encoding_in_both_cases() {
    let bundle = Bundle::new("vary");
    let router = bundle.router();
    let uri = format!("/assets/{WASM}");
    for headers in [&[][..], &[("accept-encoding", "br")][..]] {
        let answer = send(&router, "GET", &uri, headers).await;
        let vary = answer.header(header::VARY).unwrap_or_default();
        assert!(
            vary.eq_ignore_ascii_case("accept-encoding"),
            "{headers:?}: {vary:?}"
        );
    }
}

// ---- Headers ----

// Criterion: a file found under `/assets/` is kept for a year; any other file
// is revalidated. Near-misses: `/wasm/app.wasm`, a debug bundle's file with no
// hash in its name, and `/assetsx/a.js`, an existing file a rule written
// `starts_with("/assets")` keeps.
#[tokio::test]
async fn test_only_files_under_assets_are_cached_for_a_year() {
    let bundle = Bundle::new("cache");
    let router = bundle.router();
    for (uri, content, cache) in [
        (format!("/assets/{JS}"), plain(JS), IMMUTABLE),
        (format!("/assets/{CSS}"), plain(CSS), IMMUTABLE),
        ("/wasm/app.wasm".to_string(), plain("app.wasm"), NO_CACHE),
        ("/assetsx/a.js".to_string(), plain("a.js"), NO_CACHE),
        ("/index.html".to_string(), INDEX.to_vec(), NO_CACHE),
    ] {
        let answer = get(&router, &uri).await;
        assert_eq!(answer.status, StatusCode::OK, "{uri}");
        assert_eq!(answer.body, content, "{uri}");
        assert_page_headers(&answer, cache, &uri);
    }
}

// Criterion: a file under `/assets/` is still kept for a year when the browser
// revalidates it, and `index.html` still is not: a 304 replaces the headers the
// browser stored. Near-miss: the year on a success status only, which a 304 is
// not.
#[tokio::test]
async fn test_a_not_modified_answer_repeats_the_cache_rule() {
    let bundle = Bundle::new("not-modified");
    let router = bundle.router();
    for (uri, cache) in [
        (format!("/assets/{JS}"), IMMUTABLE),
        ("/".to_string(), NO_CACHE),
    ] {
        let first = get(&router, &uri).await;
        let etag = first.header(header::ETAG).unwrap_or_default();
        assert!(!etag.is_empty(), "{uri} must carry a validator");
        let again = send(&router, "GET", &uri, &[("if-none-match", etag)]).await;
        assert_eq!(again.status, StatusCode::NOT_MODIFIED, "{uri}");
        assert_page_headers(&again, cache, &uri);
    }
}

// Transition ("Backend moved back to an older version: a reload brings the
// older page"): the browser revalidates `/` with the validators of the newer
// page, and must get the older one in full. Near-miss: an `index.html` served
// with `Last-Modified` and no `ETag` — the older file's date is not after the
// browser's `If-Modified-Since`, so a 304 keeps the newer page, whose assets
// are gone.
#[tokio::test]
async fn test_a_reload_after_a_downgrade_brings_the_older_page() {
    let bundle = Bundle::new("downgrade");
    let router = bundle.router();
    let older = b"<html>the older page</html>";
    let index = bundle.dir().join("index.html");
    let set_age = |age: Duration| {
        std::fs::File::options()
            .write(true)
            .open(&index)
            .and_then(|f| f.set_modified(SystemTime::now() - age))
            .expect("set the modification time");
    };

    set_age(Duration::from_secs(60));
    let newer = get(&router, "/").await;
    assert!(newer.is_index(), "GET / must answer the newer page first");
    let validators: Vec<(&str, &str)> = [
        ("if-none-match", newer.header(header::ETAG)),
        ("if-modified-since", newer.header(header::LAST_MODIFIED)),
    ]
    .into_iter()
    .filter_map(|(name, value)| value.map(|v| (name, v)))
    .collect();

    bundle.write("index.html", older);
    set_age(Duration::from_secs(86_400));
    let reloaded = send(&router, "GET", "/", &validators).await;
    assert_eq!(reloaded.status, StatusCode::OK, "sent {validators:?}");
    assert_eq!(reloaded.body, older);
}
