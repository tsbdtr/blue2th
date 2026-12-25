// SPDX-License-Identifier: MIT OR Apache-2.0

use std::os::unix::fs::PermissionsExt as _;

use super::*;

/// A fresh directory unique to `name`, removed when dropped — on a failed
/// assertion too, with its modes put back first so that it can be.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("blue2th-test-web-ui-{name}-{}", std::process::id()));
        // A leftover from an interrupted run would be reused otherwise.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the scratch directory");
        Self(dir)
    }

    /// `web/` under the scratch directory, holding an `index.html`.
    fn bundle(&self) -> PathBuf {
        let web = self.0.join("web");
        std::fs::create_dir_all(&web).expect("create web/");
        std::fs::write(web.join("index.html"), "<html></html>").expect("write index.html");
        web
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        let _ =
            std::fs::set_permissions(self.0.join("web"), std::fs::Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

/// Whether this process ignores file modes, as root does: mode `000` proves
/// nothing there.
fn modes_are_ignored() -> bool {
    nix::unistd::geteuid().is_root()
}

/// A permission failure, as `std` words it, to compare a reported cause with.
fn denied() -> io::Error {
    io::Error::from(io::ErrorKind::PermissionDenied)
}

// ---- default_dir ----

// Criterion: the default directory is `web` in the parent of the executable's
// path. Two locations, so a constant or the working directory fails.
#[test]
fn test_default_dir_is_web_beside_the_executable() {
    for (exe, dir) in [
        ("/opt/blue2th/blue2th-server", "/opt/blue2th/web"),
        ("/home/a/web/bin/server", "/home/a/web/bin/web"),
    ] {
        assert_eq!(default_dir(Path::new(exe)), Some(PathBuf::from(dir)));
    }
    assert_eq!(default_dir(Path::new("/")), None, "a path with no parent");
}

// ---- check ----

// Criterion: a directory holding a readable `index.html` is accepted, and
// nothing else is asked of it. The refused twin, same directory without the
// file, keeps a check that accepts everything from passing.
#[test]
fn test_check_accepts_a_directory_only_with_its_index() {
    let scratch = Scratch::new("accepts");
    let web = scratch.bundle();
    assert!(check(&web).is_ok(), "{:?}", check(&web));

    std::fs::remove_file(web.join("index.html")).expect("remove index.html");
    let refused = check(&web);
    assert!(matches!(refused, Err(WebUiError::NoIndex)), "{refused:?}");
}

// Criterion: a missing path and a path that is not a directory each have their
// own reason.
#[test]
fn test_check_tells_missing_from_not_a_directory() {
    let scratch = Scratch::new("kinds");
    let missing = check(&scratch.0.join("absent"));
    assert!(matches!(missing, Err(WebUiError::Missing)), "{missing:?}");

    let file = scratch.0.join("file");
    std::fs::write(&file, "<html></html>").expect("write the file");
    let refused = check(&file);
    assert!(
        matches!(refused, Err(WebUiError::NotADirectory)),
        "{refused:?}"
    );
}

// Criterion, guard ("a readable `index.html`"): an `index.html` that is itself
// a directory is not one. Near-miss: `File::open`, which succeeds on a
// directory under Linux, and `Path::exists`.
#[test]
fn test_check_refuses_an_index_that_is_a_directory() {
    let scratch = Scratch::new("index-dir");
    std::fs::create_dir_all(scratch.0.join("index.html")).expect("create index.html/");
    let refused = check(&scratch.0);
    assert!(matches!(refused, Err(WebUiError::NoIndex)), "{refused:?}");
}

// Criterion (guard, "unreadable is not missing"): a directory of mode `000`,
// an `index.html` of mode `000`, and a directory under an unreadable parent
// are all unreadable, with the I/O error kept as the cause. Near-misses: each
// one exists, and `Path::exists` or `is_dir` answers `false` for the last and
// for the first one's `index.html`, which reads as missing.
#[test]
fn test_check_reports_an_unreadable_directory_with_its_cause() {
    if modes_are_ignored() {
        return;
    }
    for (name, locked) in [
        ("locked-dir", "web"),
        ("locked-index", "web/index.html"),
        ("locked-parent", ""),
    ] {
        let scratch = Scratch::new(name);
        let web = scratch.bundle();
        set_mode(&scratch.0.join(locked), 0o000);
        let refused = check(&web);
        assert!(
            matches!(&refused, Err(WebUiError::Unreadable(cause))
                if cause.kind() == io::ErrorKind::PermissionDenied),
            "{name}: {refused:?}"
        );
    }
}

// Criterion: every reason reads differently, none is empty, and the ones that
// come from an I/O error carry its text and expose it as their source.
#[test]
fn test_every_reason_is_worded_differently_and_keeps_its_cause() {
    use std::error::Error as _;
    let reasons = [
        WebUiError::Missing,
        WebUiError::NotADirectory,
        WebUiError::NoIndex,
        WebUiError::Unreadable(denied()),
        WebUiError::NoExecutablePath(denied()),
    ];
    let texts: std::collections::BTreeSet<String> =
        reasons.iter().map(ToString::to_string).collect();
    assert_eq!(texts.len(), reasons.len(), "{texts:?}");
    assert!(texts.iter().all(|t| !t.trim().is_empty()), "{texts:?}");

    let cause = denied().to_string();
    for reason in &reasons {
        let from_io = matches!(
            reason,
            WebUiError::Unreadable(_) | WebUiError::NoExecutablePath(_)
        );
        assert_eq!(reason.source().is_some(), from_io, "{reason:?}");
        assert_eq!(reason.to_string().contains(&cause), from_io, "{reason}");
    }
    assert!(
        WebUiError::NoIndex.to_string().contains("index.html"),
        "the reason names the file that is absent"
    );
}

// ---- startup ----

// Criterion: `--web-ui` alone serves the `web/` beside the executable, and an
// explicit directory is served as typed. Both directories are servable and
// distinct, so ignoring either argument fails.
#[test]
fn test_startup_serves_the_default_or_the_explicit_directory() {
    let beside = Scratch::new("startup-default");
    let web = beside.bundle();
    let other = Scratch::new("startup-explicit");
    let explicit = other.bundle();
    let exe = || Ok(beside.0.join("blue2th-server"));

    assert_eq!(startup(None, exe()), Startup::Serve(web));
    assert_eq!(
        // Cloned: `explicit` is also the path passed in.
        startup(Some(&explicit), exe()),
        Startup::Serve(explicit.clone())
    );
}

// Criterion (non-nominal): a relative `<DIR>` is resolved against the working
// directory — cargo runs this test in the crate's root. Near-miss: joining it
// to the executable's directory, where nothing exists.
#[test]
fn test_startup_resolves_a_relative_directory_against_the_working_directory() {
    let relative = Path::new("tests/fixtures/web_bundle");
    let served = startup(Some(relative), Ok(PathBuf::from("/nowhere/blue2th-server")));
    assert!(
        matches!(&served, Startup::Serve(dir)
            if dir == relative || *dir == Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)),
        "{served:?}"
    );
}

// Criterion: a refused directory, default or explicit, is a warning reading
// `web interface not served: <path>: <reason>`, with the path that was tried.
#[test]
fn test_startup_refuses_with_the_path_and_the_reason() {
    let scratch = Scratch::new("startup-refused");
    let default = scratch.0.join("web");
    let explicit = scratch.0.join("dist");
    std::fs::create_dir_all(&explicit).expect("create dist/");
    let exe = || Ok(scratch.0.join("blue2th-server"));

    assert_eq!(
        startup(None, exe()),
        Startup::Refused(format!(
            "web interface not served: {}: {}",
            default.display(),
            WebUiError::Missing
        ))
    );
    assert_eq!(
        startup(Some(&explicit), exe()),
        Startup::Refused(format!(
            "web interface not served: {}: {}",
            explicit.display(),
            WebUiError::NoIndex
        ))
    );
}

// Criterion (non-nominal): when the executable's own path cannot be read, the
// default directory is refused with the same warning — no path is known, so it
// names `web` — and the cause. Guard ("default directory only"): the same
// failure does not touch an explicit directory.
#[test]
fn test_startup_without_an_executable_path_refuses_the_default_only() {
    assert_eq!(
        startup(None, Err(denied())),
        Startup::Refused(format!(
            "web interface not served: web: {}",
            WebUiError::NoExecutablePath(denied())
        ))
    );

    let scratch = Scratch::new("startup-no-exe");
    let web = scratch.bundle();
    assert_eq!(
        startup(Some(&web), Err(denied())),
        // Cloned: `web` is also the path passed in.
        Startup::Serve(web.clone())
    );
}

// ---- the lines ----

// Criterion: the warning is `web interface not served: <path>: <reason>`.
#[test]
fn test_refused_line_carries_the_path_and_the_reason() {
    let reason = WebUiError::Unreadable(denied());
    let line = refused_line(Path::new("/opt/blue2th/web"), &reason);
    assert_eq!(
        line,
        format!("web interface not served: /opt/blue2th/web: {reason}")
    );
    assert!(line.contains(&denied().to_string()), "{line}");
}

// Criterion: the served line is `web interface: <url>/` with the URL the
// pairing banner advertises: the detected LAN address, never `0.0.0.0`.
#[test]
fn test_served_line_carries_the_advertised_url() {
    let lan = Some(std::net::Ipv4Addr::new(192, 168, 1, 10));
    let url = crate::advertised_url_from("0.0.0.0:4000", lan, crate::Scheme::Https);
    assert_eq!(
        served_line(&url),
        "web interface: https://192.168.1.10:4000/"
    );
    assert_eq!(
        served_line("http://127.0.0.1:4000"),
        "web interface: http://127.0.0.1:4000/"
    );
}
