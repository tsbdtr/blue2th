// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser frontend served at `/` (`--web-ui`, #161).
//!
//! The page is a directory read from disk: the output of `dx build --platform
//! web`. It is mounted beside `ROUTES`, as the router's outer fallback, and it
//! is public: the token guards the API the page calls, not the page.

use std::{
    fmt, io,
    path::{Path, PathBuf},
};

use axum::{
    extract::Request,
    http::{header, HeaderValue, StatusCode},
    middleware::{from_fn, Next},
    response::{IntoResponse, Response},
    Router,
};
use tower_http::services::{ServeDir, ServeFile};

/// The directory looked up beside the executable, as the release tarball
/// ships it.
const DEFAULT_DIR_NAME: &str = "web";

/// The page itself, at the root of the directory.
const INDEX: &str = "index.html";

/// The directory of the bundle whose files carry a content hash in their name.
const ASSETS: &str = "assets";

/// For a file whose name changes with its content.
const CACHE_FOREVER: HeaderValue = HeaderValue::from_static("public, max-age=31536000, immutable");

/// For everything else: kept, but revalidated on each use. On a 404 too, or a
/// browser could remember that a file of the next version does not exist.
const REVALIDATE: HeaderValue = HeaderValue::from_static("no-cache");

/// No other site may show the page in a frame: a click on that site would
/// otherwise land on the speakers' controls.
const NO_FRAMING: HeaderValue = HeaderValue::from_static("frame-ancestors 'none'");

/// Why a directory cannot be served as the web interface.
#[derive(Debug)]
pub enum WebUiError {
    /// Nothing exists at the path.
    Missing,
    /// The path exists and is not a directory.
    NotADirectory,
    /// The directory holds no `index.html` file.
    NoIndex,
    /// The directory, or its `index.html`, cannot be read.
    Unreadable(io::Error),
    /// The executable's own path, which the default directory sits beside,
    /// cannot be read.
    NoExecutablePath(io::Error),
}

impl fmt::Display for WebUiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(f, "no such directory"),
            Self::NotADirectory => write!(f, "not a directory"),
            Self::NoIndex => write!(f, "it holds no {INDEX} file"),
            Self::Unreadable(cause) => write!(f, "cannot be read: {cause}"),
            Self::NoExecutablePath(cause) => {
                write!(f, "the executable's own path cannot be read: {cause}")
            },
        }
    }
}

impl std::error::Error for WebUiError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Missing | Self::NotADirectory | Self::NoIndex => None,
            Self::Unreadable(cause) | Self::NoExecutablePath(cause) => Some(cause),
        }
    }
}

/// What a start with `--web-ui` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Startup {
    /// Mount the page over this directory.
    Serve(PathBuf),
    /// Mount nothing, and log this warning.
    Refused(String),
}

/// The default directory: `web` beside the executable at `exe`, an already
/// resolved path. `None` when `exe` has no parent. Pure.
pub fn default_dir(exe: &Path) -> Option<PathBuf> {
    exe.parent().map(|parent| parent.join(DEFAULT_DIR_NAME))
}

/// Whether `dir` can be served: a directory holding a readable `index.html`.
pub fn check(dir: &Path) -> Result<(), WebUiError> {
    // `metadata` rather than `Path::exists`, which answers `false` for a path
    // it may not look at: an unreadable directory would read as a missing one.
    let found = std::fs::metadata(dir).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => WebUiError::Missing,
        _ => WebUiError::Unreadable(e),
    })?;
    if !found.is_dir() {
        return Err(WebUiError::NotADirectory);
    }
    let index = dir.join(INDEX);
    let found = std::fs::metadata(&index).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => WebUiError::NoIndex,
        _ => WebUiError::Unreadable(e),
    })?;
    // Before the open, which succeeds on a directory.
    if !found.is_file() {
        return Err(WebUiError::NoIndex);
    }
    std::fs::File::open(&index)
        .map(drop)
        .map_err(WebUiError::Unreadable)
}

/// What to do for `--web-ui`: `requested` is its value, `None` for the bare
/// option. `exe` is the executable's path (`std::env::current_exe()`), used for
/// the default directory only.
pub fn startup(requested: Option<&Path>, exe: io::Result<PathBuf>) -> Startup {
    let dir = match requested {
        Some(dir) => Ok(dir.to_path_buf()),
        None => exe.and_then(|exe| {
            default_dir(&exe).ok_or_else(|| io::Error::other("it has no parent directory"))
        }),
    };
    match dir {
        Ok(dir) => match check(&dir) {
            Ok(()) => Startup::Serve(dir),
            Err(reason) => Startup::Refused(refused_line(&dir, &reason)),
        },
        Err(cause) => Startup::Refused(refused_line(
            Path::new(DEFAULT_DIR_NAME),
            &WebUiError::NoExecutablePath(cause),
        )),
    }
}

/// Mount the page `--web-ui` asks for and log its address under `url`, or log
/// why it cannot be served and hand `router` back as it came. `requested` and
/// `exe` are those of [`startup`].
///
/// A directory that cannot be served costs the page, never the backend: the
/// phone does not need it.
pub fn mount_if_servable(
    router: Router,
    requested: Option<&Path>,
    exe: io::Result<PathBuf>,
    url: &str,
) -> Router {
    match startup(requested, exe) {
        Startup::Serve(dir) => {
            tracing::info!("{}", served_line(url));
            mount(router, &dir)
        },
        Startup::Refused(warning) => {
            tracing::warn!("{warning}");
            router
        },
    }
}

/// Serve the page in `dir` for every path `router` does not answer itself.
pub fn mount(router: Router, dir: &Path) -> Router {
    let index = Router::new()
        .fallback_service(ServeFile::new(dir.join(INDEX)))
        .layer(from_fn(only_client_routes));
    let files = ServeDir::new(dir)
        .precompressed_br()
        // A directory is not a file: it goes through the same rule as any other
        // path that names none, instead of a redirect to a trailing slash.
        .append_index_html_on_directories(false)
        .fallback(index);
    let page = Router::new()
        .fallback_service(files)
        .layer(from_fn(page_rules));
    router.fallback_service(page)
}

/// The first segment of `path`, extra leading slashes skipped as [`ServeDir`]
/// skips them. Pure.
fn first_segment(path: &str) -> &str {
    path.split('/')
        .find(|segment| !segment.is_empty())
        .unwrap_or_default()
}

/// Whether `path`, which names no file, is one of the page's own routes, which
/// `index.html` answers so that a reload finds its way back. Pure.
///
/// A dot in the last segment means a file was asked for, and nothing under
/// `/assets/` is a route: answering HTML for a script of an older version would
/// hide that it is gone.
fn is_client_route(path: &str) -> bool {
    let last = path.rsplit('/').next().unwrap_or_default();
    first_segment(path) != ASSETS && !last.contains('.')
}

/// Let only the page's own routes reach `index.html`.
async fn only_client_routes(request: Request, next: Next) -> Response {
    if is_client_route(request.uri().path()) {
        next.run(request).await
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

/// What holds for every answer of the page: never one under the API prefix, and
/// the two headers.
async fn page_rules(request: Request, next: Next) -> Response {
    let segment = first_segment(request.uri().path());
    // The nested API router answers its own unknown paths, but not `/api/` nor
    // `//api/…`, which axum does not take for the prefix. By segment: `/apiary`
    // is a path of the page.
    if segment == blue2th_proto::API_PREFIX.trim_start_matches('/') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let in_assets = segment == ASSETS;
    let mut response = next.run(request).await;
    let status = response.status();
    // A 304 repeats what the 200 said, or the browser forgets the year.
    let found = status.is_success() || status == StatusCode::NOT_MODIFIED;
    let cache = if in_assets && found {
        CACHE_FOREVER
    } else {
        REVALIDATE
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, cache);
    headers.insert(header::CONTENT_SECURITY_POLICY, NO_FRAMING);
    response
}

/// The line logged when the page is served, for the advertised `url`.
pub fn served_line(url: &str) -> String {
    format!("web interface: {url}/")
}

/// The warning logged when `path` cannot be served.
pub fn refused_line(path: &Path, reason: &WebUiError) -> String {
    format!("web interface not served: {}: {reason}", path.display())
}

#[cfg(test)]
mod tests;
