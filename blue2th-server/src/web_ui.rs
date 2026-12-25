// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser frontend served at `/` (`--web-ui`, #161).
//!
//! Red-phase stubs: every body below is a typed placeholder.

use std::{
    fmt, io,
    path::{Path, PathBuf},
};

use axum::Router;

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
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        Ok(())
    }
}

impl std::error::Error for WebUiError {}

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
pub fn default_dir(_exe: &Path) -> Option<PathBuf> {
    None
}

/// Whether `dir` can be served: a directory holding a readable `index.html`.
pub fn check(_dir: &Path) -> Result<(), WebUiError> {
    Ok(())
}

/// What to do for `--web-ui`: `requested` is its value, `None` for the bare
/// option. `exe` is the executable's path (`std::env::current_exe()`), used for
/// the default directory only.
pub fn startup(_requested: Option<&Path>, _exe: io::Result<PathBuf>) -> Startup {
    Startup::Refused(String::new())
}

/// Serve the page in `dir` for every path `router` does not answer itself.
pub fn mount(router: Router, _dir: &Path) -> Router {
    router
}

/// The line logged when the page is served, for the advertised `url`.
pub fn served_line(_url: &str) -> String {
    String::new()
}

/// The warning logged when `path` cannot be served.
pub fn refused_line(_path: &Path, _reason: &WebUiError) -> String {
    String::new()
}

#[cfg(test)]
mod tests;
