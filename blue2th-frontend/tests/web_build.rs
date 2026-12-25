// SPDX-License-Identifier: MIT OR Apache-2.0

//! The browser build (#159), pinned on the files that make it possible.
//!
//! `cargo test` runs on the host and never compiles the wasm target, so nothing
//! in it would notice `tokio` creeping back into the browser tree, the `web`
//! feature disappearing, or the CI job that does build for the browser being
//! dropped. These assert on the manifest, the CI workflow and the shared
//! sources instead. They cannot replace the wasm build itself — that is what the
//! `web` CI job is for.
//!
//! Since #175 they also pin where the renderer comes from: the Android target,
//! never a default feature, so no host build compiles the desktop renderer.

use std::path::Path;

/// The target-table key that keeps a dependency off the browser build. Compared
/// with whitespace removed, so the spacing of the key is free.
const NATIVE_ONLY: &str = "cfg(not(target_arch=\"wasm32\"))";

/// The target-table key that keeps a dependency on the browser build only.
const WASM_ONLY: &str = "cfg(target_arch=\"wasm32\")";

/// The target-table key that keeps a dependency on the Android build only.
const ANDROID_ONLY: &str = "cfg(target_os=\"android\")";

/// The dioxus features that select a renderer.
const RENDERERS: [&str; 3] = ["mobile", "desktop", "web"];

/// The dependency tables of a manifest, or of one of its `[target.<key>]`.
const DEPENDENCY_KINDS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

/// The crates only the desktop renderer brings into a host build (#175).
const HOST_FORBIDDEN: [&str; 9] = [
    "wry",
    "dioxus-desktop",
    "webkit2gtk",
    "gtk",
    "soup3",
    "javascriptcore-rs",
    "muda",
    "libxdo",
    "openssl-sys",
];

/// The native packages the server build needs, and all CI installs (#175):
/// D-Bus for bluer, PipeWire for pipewire-rs, clang and libclang for its
/// bindgen step.
const SERVER_PACKAGES: [&str; 5] = [
    "pkg-config",
    "libdbus-1-dev",
    "libpipewire-0.3-dev",
    "libclang-dev",
    "clang",
];

/// Reads a file relative to the crate manifest. An unreadable file yields an
/// empty string and fails the assertion here, rather than `panic!`.
fn read(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        !content.is_empty(),
        "{} must exist and be readable",
        path.display()
    );
    content
}

/// The crate manifest, parsed. A parse error fails the assertion here rather
/// than `expect`: clippy's test allowance does not reach a free function.
fn manifest() -> toml::Table {
    parse("Cargo.toml")
}

/// The TOML file at `relative` to the crate manifest, parsed.
fn parse(relative: &str) -> toml::Table {
    let parsed = read(relative).parse::<toml::Table>();
    assert!(parsed.is_ok(), "{relative} must parse: {parsed:?}");
    parsed.unwrap_or_default()
}

/// The `[target.<key>.dependencies]` table whose key equals `key` once
/// whitespace is removed.
fn target_dependencies(manifest: &toml::Table, key: &str) -> Option<toml::Table> {
    let targets = manifest.get("target")?.as_table()?;
    targets
        .iter()
        .find(|(k, _)| k.chars().filter(|c| !c.is_whitespace()).collect::<String>() == key)
        .and_then(|(_, v)| v.get("dependencies"))
        .and_then(|d| d.as_table())
        .cloned()
}

/// The string array at `value[field]`, empty when absent.
fn strings(value: Option<&toml::Value>, field: &str) -> Vec<String> {
    value
        .and_then(|v| v.get(field))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn feature(manifest: &toml::Table, name: &str) -> Option<Vec<String>> {
    manifest
        .get("features")
        .and_then(|f| f.get(name))
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect()
        })
}

// ── Cargo.toml ───────────────────────────────────────────────────────────────

// Criterion: `dioxus = { features = ["router"] }` — no platform feature on the
// shared dependency line, so the browser build gets `web` alone and no host
// build gets a renderer (#175).
#[test]
fn test_dioxus_dependency_names_no_platform_feature() {
    let manifest = manifest();
    let dioxus = manifest.get("dependencies").and_then(|d| d.get("dioxus"));

    assert!(dioxus.is_some(), "dioxus must stay a dependency");
    assert_eq!(
        strings(dioxus, "features"),
        vec!["router".to_owned()],
        "the shared dioxus line carries `router` only; the renderer comes from the \
         Android target table or the `web` feature"
    );
}

// ── #175: the renderer is a property of the target ──────────────────────────
//
// These replace #159's `test_mobile_stays_the_default_feature`. Its guarantee,
// "Android gets its renderer", no longer comes from a default feature: the
// Android-only dioxus dependency carries `mobile`, and no host build sees it.

/// The renderer a `[features]` entry enables directly — `dioxus/mobile`,
/// `dioxus?/web` — or `None`. Compared on whole names, never on a prefix:
/// `dioxus-sdk/web` enables another crate's feature, not a dioxus renderer.
fn renderer_of(entry: &str) -> Option<&str> {
    let (dependency, feature) = entry.split_once('/')?;
    (dependency.trim_end_matches('?') == "dioxus" && RENDERERS.contains(&feature))
        .then_some(feature)
}

/// Every renderer `default` enables, walking `[features]` through every local
/// feature it names, as `"<feature> -> dioxus/<renderer>"`. Empty for an empty
/// or absent `default`: there, the empty list is the intended value.
fn default_renderers(manifest: &toml::Table) -> Vec<String> {
    let mut pending = vec!["default".to_owned()];
    let mut seen: Vec<String> = Vec::new();
    let mut found = Vec::new();
    while let Some(name) = pending.pop() {
        if seen.contains(&name) {
            continue;
        }
        for entry in feature(manifest, &name).unwrap_or_default() {
            if let Some(renderer) = renderer_of(&entry) {
                found.push(format!("{name} -> dioxus/{renderer}"));
            } else if feature(manifest, &entry).is_some() {
                pending.push(entry);
            }
        }
        seen.push(name);
    }
    found
}

/// Every dependency table of `manifest` — shared, dev and build, then each
/// `[target.<key>]`'s — named by its path, with the target key's whitespace
/// removed.
fn dependency_tables(manifest: &toml::Table) -> Vec<(String, toml::Table)> {
    let mut tables = Vec::new();
    for kind in DEPENDENCY_KINDS {
        if let Some(table) = manifest.get(kind).and_then(|t| t.as_table()) {
            tables.push((kind.to_owned(), table.clone()));
        }
    }
    let targets = manifest.get("target").and_then(|t| t.as_table());
    for (key, target) in targets.into_iter().flatten() {
        let key: String = key.chars().filter(|c| !c.is_whitespace()).collect();
        for kind in DEPENDENCY_KINDS {
            if let Some(table) = target.get(kind).and_then(|t| t.as_table()) {
                tables.push((format!("target.{key}.{kind}"), table.clone()));
            }
        }
    }
    tables
}

/// Every dioxus entry of `manifest`, renamed ones included, with the path of
/// the table that holds it.
fn dioxus_entries(manifest: &toml::Table) -> Vec<(String, toml::Value)> {
    dependency_tables(manifest)
        .into_iter()
        .flat_map(|(site, table)| {
            table
                .into_iter()
                .filter(|(name, dependency)| {
                    name == "dioxus"
                        || dependency.get("package").and_then(|p| p.as_str()) == Some("dioxus")
                })
                .map(move |(_, dependency)| (site.clone(), dependency))
        })
        .collect()
}

/// Every place in `manifest` that enables `dioxus/mobile`: a dependency table
/// whose dioxus entry lists `mobile`, and a `[features]` entry that enables it
/// — or that is itself called `mobile`, whatever it enables.
fn mobile_renderer_sites(manifest: &toml::Table) -> Vec<String> {
    let mut sites: Vec<String> = dioxus_entries(manifest)
        .into_iter()
        .filter(|(_, dependency)| {
            strings(Some(dependency), "features")
                .iter()
                .any(|f| f == "mobile")
        })
        .map(|(site, _)| site)
        .collect();
    let features = manifest.get("features").and_then(|f| f.as_table());
    for name in features.into_iter().flat_map(|f| f.keys()) {
        let enables = feature(manifest, name)
            .unwrap_or_default()
            .iter()
            .any(|entry| renderer_of(entry) == Some("mobile"));
        if name == "mobile" || enables {
            sites.push(format!("features.{name}"));
        }
    }
    sites
}

/// The path `mobile_renderer_sites` gives the one table allowed to enable the
/// mobile renderer.
fn android_site() -> String {
    format!("target.{ANDROID_ONLY}.dependencies")
}

// Criterion: `[target.'cfg(target_os = "android")'.dependencies]` declares
// `dioxus` with features `["mobile"]` — exactly, so the Android build gets its
// renderer and nothing more.
#[test]
fn test_android_target_dependency_enables_the_mobile_renderer() {
    let manifest = manifest();
    let android = target_dependencies(&manifest, ANDROID_ONLY);
    let dioxus = android.as_ref().and_then(|t| t.get("dioxus"));

    assert!(
        dioxus.is_some(),
        "dioxus must be a dependency of [target.'{ANDROID_ONLY}'.dependencies]"
    );
    assert_eq!(
        strings(dioxus, "features"),
        vec!["mobile".to_owned()],
        "the Android dioxus entry carries the mobile renderer, and only it"
    );
}

// Criterion: `[features]` keeps no default: `default` is empty or absent. The
// strictest reading of "empty (or absent)": a default carrying a non-renderer
// feature fails here too, though the transitive walk below would accept it.
#[test]
fn test_default_feature_set_is_empty() {
    let manifest = manifest();

    assert_eq!(
        feature(&manifest, "default").unwrap_or_default(),
        Vec::<String>::new(),
        "`default` must be empty or absent: the renderer comes from the target"
    );
}

// Criterion: no feature listed in `default`, directly or through another
// feature, enables `dioxus/mobile`, `dioxus/desktop` or `dioxus/web`. The
// checker's own near-misses are pinned in
// `test_default_renderer_walk_refuses_indirect_and_non_mobile_renderers`.
#[test]
fn test_no_default_feature_enables_a_renderer() {
    let manifest = manifest();

    assert_eq!(
        default_renderers(&manifest),
        Vec::<String>::new(),
        "a renderer in `default` comes back into every host build"
    );
}

// Criterion: the `[features]` table keeps `web = ["dioxus/web"]` and loses
// `mobile`; the only dependency entry that enables `dioxus/mobile` sits under
// exactly `cfg(target_os = "android")`. The checker's own near-misses are
// pinned in `test_mobile_site_check_accepts_only_the_exact_android_key`.
#[test]
fn test_only_the_android_target_enables_the_mobile_renderer() {
    let manifest = manifest();

    assert_eq!(
        mobile_renderer_sites(&manifest),
        vec![android_site()],
        "only [target.'{ANDROID_ONLY}'.dependencies] may enable dioxus/mobile, \
         and no `mobile` feature may remain"
    );
}

// Criterion: the dioxus version is declared once, in the workspace
// `[workspace.dependencies]` (`dioxus = "0.7.10"`, no features there), and both
// frontend entries are `workspace = true` and add only their features.
// Near-miss: an Android entry with its own `version = "0.7.10"`, which builds
// identically today and drifts on the next bump.
#[test]
fn test_dioxus_version_is_declared_once_in_the_workspace() {
    let workspace = parse("../Cargo.toml");
    let declared = workspace
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|d| d.get("dioxus"));
    let version = declared.and_then(|d| {
        d.as_str()
            .or_else(|| d.get("version").and_then(|v| v.as_str()))
    });
    let extra: Vec<String> = declared
        .and_then(|d| d.as_table())
        .map(|t| t.keys().filter(|k| *k != "version").cloned().collect())
        .unwrap_or_default();

    assert_eq!(
        version,
        Some("0.7.10"),
        "[workspace.dependencies] must declare dioxus 0.7.10, the version dx is pinned to"
    );
    assert!(
        extra.is_empty(),
        "the workspace dioxus carries its version only; each frontend entry adds its features, got {extra:?}"
    );

    let manifest = manifest();
    let entries = dioxus_entries(&manifest);
    let mut sites: Vec<String> = entries.iter().map(|(site, _)| site.clone()).collect();
    sites.sort();
    let mut expected = vec!["dependencies".to_owned(), android_site()];
    expected.sort();
    assert_eq!(
        sites, expected,
        "the frontend declares dioxus twice: shared (router) and Android (mobile)"
    );

    for (site, dependency) in &entries {
        assert_eq!(
            dependency.get("workspace").and_then(|w| w.as_bool()),
            Some(true),
            "the dioxus entry of [{site}] must be `workspace = true`"
        );
        let keys: Vec<&String> = dependency
            .as_table()
            .map(|t| t.keys().collect())
            .unwrap_or_default();
        assert!(
            keys.iter().all(|k| *k == "workspace" || *k == "features"),
            "the dioxus entry of [{site}] adds only its features to the workspace one, got keys {keys:?}"
        );
    }
}

/// The versions every `dioxus-cli@<version>` names in the workflow at
/// `relative`, comment lines dropped.
fn dioxus_cli_pins(relative: &str) -> Vec<String> {
    read(relative)
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .flat_map(|line| line.split("dioxus-cli@").skip(1))
        .filter_map(|rest| rest.split_whitespace().next().map(str::to_owned))
        .collect()
}

/// Every version of `name` that `Cargo.lock` resolves.
fn locked_versions(name: &str) -> Vec<String> {
    let lock = parse("../Cargo.lock");
    lock.get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .filter(|package| package.get("name").and_then(|n| n.as_str()) == Some(name))
        .filter_map(|package| package.get("version").and_then(|v| v.as_str()))
        .map(str::to_owned)
        .collect()
}

// Criterion: the workspace's dioxus is "kept in step with the pinned
// dioxus-cli" (the comment above it in the root Cargo.toml). dx reads back the
// asset symbols the library embeds in the binary, and names a dioxus/dioxus-cli
// mismatch as the likely cause when it cannot. The version compared is the
// locked one, the one compiled: `dioxus = "0.7.10"` is a caret requirement, and
// a `cargo update` could move the lock to 0.7.11 under an unchanged manifest.
// Near-miss: release.yml's dx bumped and ci.yml's left behind.
#[test]
fn test_every_pinned_dioxus_cli_matches_the_locked_dioxus() {
    let locked = locked_versions("dioxus");

    assert_eq!(
        locked,
        vec!["0.7.10".to_owned()],
        "Cargo.lock resolves one dioxus, the workspace's 0.7.10"
    );
    for workflow in [
        "../.github/workflows/ci.yml",
        "../.github/workflows/release.yml",
    ] {
        let pins = dioxus_cli_pins(workflow);
        assert!(!pins.is_empty(), "{workflow} must pin dioxus-cli");
        assert!(
            pins.iter().all(|pin| *pin == locked[0]),
            "{workflow} pins dioxus-cli {pins:?}, the app compiles dioxus {}",
            locked[0]
        );
    }
}

// Pins the checker of `test_no_default_feature_enables_a_renderer` on the
// spec's guards, since the real manifest exercises none of them once green.
// Near-misses: `default = ["app"]` with `app = ["dioxus/mobile"]` (a check of
// `default`'s direct entries accepts it); `default = ["web"]` (a check for
// `mobile` alone accepts it). Accepted: an empty or absent `default`; a
// default naming `web-storage`, which a substring match on `web` would refuse;
// and one reaching `dioxus-sdk/web`, which a prefix match on `dioxus` would.
#[test]
fn test_default_renderer_walk_refuses_indirect_and_non_mobile_renderers() {
    let refused = [
        "[features]\ndefault = [\"app\"]\napp = [\"dioxus/mobile\"]\n",
        "[features]\ndefault = [\"web\"]\nweb = [\"dioxus/web\"]\n",
        "[features]\ndefault = [\"a\"]\na = [\"b\"]\nb = [\"dioxus?/desktop\"]\n",
        "[features]\ndefault = [\"a\"]\na = [\"a\", \"dioxus/mobile\"]\n",
    ];
    for fixture in refused {
        let manifest = fixture.parse::<toml::Table>().unwrap_or_default();
        assert!(
            !default_renderers(&manifest).is_empty(),
            "a renderer reached from `default` must be refused:\n{fixture}"
        );
    }

    let accepted = [
        "[features]\ndefault = []\nweb = [\"dioxus/web\"]\n",
        "[features]\nweb = [\"dioxus/web\"]\n",
        "[package]\nname = \"x\"\n",
        "[features]\ndefault = [\"web-storage\"]\nweb-storage = [\"dep:web-sys\"]\nweb = [\"dioxus/web\"]\n",
        "[features]\ndefault = [\"sdk\"]\nsdk = [\"dioxus-sdk/web\"]\n",
    ];
    for fixture in accepted {
        let manifest = fixture.parse::<toml::Table>().unwrap_or_default();
        assert_eq!(
            default_renderers(&manifest),
            Vec::<String>::new(),
            "no renderer is reachable from `default` here:\n{fixture}"
        );
    }
}

// Pins the checker of `test_only_the_android_target_enables_the_mobile_renderer`
// on the spec's "Android exactly" guard. Near-misses: `mobile` under
// `cfg(not(target_arch = "wasm32"))`, `cfg(unix)` or `cfg(target_os = "linux")`
// — each still builds Android correctly, and each puts the renderer back into
// the host build. Only the exact Android key passes, whatever its spacing.
#[test]
fn test_mobile_site_check_accepts_only_the_exact_android_key() {
    let dioxus = "dioxus = { workspace = true, features = [\"mobile\"] }";
    let refused = [
        "cfg(not(target_arch = \"wasm32\"))",
        "cfg(unix)",
        "cfg(target_os = \"linux\")",
        "cfg(any(target_os = \"android\", unix))",
    ];
    for key in refused {
        let fixture = format!("[target.'{key}'.dependencies]\n{dioxus}\n");
        let manifest = fixture.parse::<toml::Table>().unwrap_or_default();
        assert_ne!(
            mobile_renderer_sites(&manifest),
            vec![android_site()],
            "mobile under a key that includes the host must be refused:\n{fixture}"
        );
    }

    let renamed = format!(
        "[target.'cfg(unix)'.dependencies]\ndx = {{ package = \"dioxus\", features = [\"mobile\"] }}\n\
         [target.'cfg(target_os = \"android\")'.dependencies]\n{dioxus}\n"
    );
    let feature_too = format!(
        "[target.'cfg(target_os = \"android\")'.dependencies]\n{dioxus}\n\
         [features]\nmobile = []\n"
    );
    for fixture in [renamed, feature_too] {
        let manifest = fixture.parse::<toml::Table>().unwrap_or_default();
        assert_ne!(
            mobile_renderer_sites(&manifest),
            vec![android_site()],
            "a second site enabling mobile must be refused:\n{fixture}"
        );
    }

    for key in ["cfg(target_os = \"android\")", "cfg(target_os=\"android\")"] {
        let fixture = format!("[target.'{key}'.dependencies]\n{dioxus}\n");
        let manifest = fixture.parse::<toml::Table>().unwrap_or_default();
        assert_eq!(
            mobile_renderer_sites(&manifest),
            vec![android_site()],
            "the exact Android key is the one accepted site:\n{fixture}"
        );
    }
}

/// The crate names of `cargo tree -p blue2th-frontend` for the host, offline,
/// over the normal, build and dev edges: every crate `cargo test` compiles for
/// the frontend. A command that fails fails the assertion here; one that
/// prints nothing fails the caller's `dioxus` check, rather than reading as
/// "no renderer".
fn host_tree_crates() -> Vec<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = std::process::Command::new(cargo)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "tree",
            "--offline",
            "-p",
            "blue2th-frontend",
            "-e",
            "normal,build,dev",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output();
    assert!(
        output.as_ref().is_ok_and(|o| o.status.success()),
        "cargo tree must run offline on the host tree: {output:?}"
    );
    let stdout = output.map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
        .collect()
}

// Criterion: the host tree contains none of `wry`, `dioxus-desktop`,
// `webkit2gtk`, `gtk`, `soup3`, `javascriptcore-rs`, `muda`, `libxdo`,
// `openssl-sys`. The behavioural proof behind the manifest checks: it also
// catches a renderer or a GTK crate arriving through another dependency. Names
// compare whole, so `gtk` does not match `gtk-sys`. Host only: the host crates
// are the ones `cargo test` has just compiled, so `--offline` always finds
// them, whereas the Android-only crates may not be in a fresh clone's cache.
#[test]
fn test_host_tree_carries_no_desktop_renderer() {
    let crates = host_tree_crates();

    assert!(
        crates.iter().any(|c| c == "dioxus"),
        "the host tree must be read, and must contain dioxus: {crates:?}"
    );
    let found: Vec<&String> = crates
        .iter()
        .filter(|c| HOST_FORBIDDEN.contains(&c.as_str()))
        .collect();
    assert!(
        found.is_empty(),
        "the host build must compile no desktop renderer, found {found:?}"
    );
}

// Criterion: a new `web = ["dioxus/web"]` feature.
#[test]
fn test_web_feature_enables_the_dioxus_web_renderer() {
    let manifest = manifest();

    assert_eq!(
        feature(&manifest, "web"),
        Some(vec!["dioxus/web".to_owned()]),
        "`web` must enable dioxus/web, and nothing else"
    );
}

// Criterion: `tokio` and `mdns-sd` are dependencies of
// `cfg(not(target_arch = "wasm32"))` only. Near-miss: a gate on
// `target_os = "android"` would also keep them off wasm, but would take them
// off the host build, where clippy and the tests check the native code — only
// the exact `not(wasm32)` key passes.
#[test]
fn test_tokio_and_mdns_sd_are_native_only_dependencies() {
    let manifest = manifest();
    let shared = manifest
        .get("dependencies")
        .and_then(|d| d.as_table())
        .cloned()
        .unwrap_or_default();
    let native = target_dependencies(&manifest, NATIVE_ONLY);

    for name in ["tokio", "mdns-sd"] {
        assert!(
            !shared.contains_key(name),
            "{name} must not be a dependency of every target: it does not build on wasm"
        );
        assert!(
            native.as_ref().is_some_and(|t| t.contains_key(name)),
            "{name} must be a dependency of [target.'{NATIVE_ONLY}'.dependencies]"
        );
    }
}

// Criterion: no behaviour change on Android — the native tokio keeps the
// features the app runs on (`time` for the timers, `rt` for the runtime handle
// `lifecycle` captures).
#[test]
fn test_native_tokio_keeps_its_time_and_rt_features() {
    let manifest = manifest();
    let native = target_dependencies(&manifest, NATIVE_ONLY);
    let tokio = native.as_ref().and_then(|t| t.get("tokio"));
    let features = strings(tokio, "features");

    for wanted in ["time", "rt"] {
        assert!(
            features.iter().any(|f| f == wanted),
            "the native tokio must keep feature `{wanted}`, got {features:?}"
        );
    }
}

// Criterion: `gloo-timers` (0.3, feature `futures`) is a dependency of
// `cfg(target_arch = "wasm32")` only. Near-miss: gloo-timers in the shared
// `[dependencies]` compiles on the host too, and would then be one import away
// from replacing tokio's timer on Android.
#[test]
fn test_gloo_timers_is_a_wasm_only_dependency_with_futures() {
    let manifest = manifest();
    let shared = manifest
        .get("dependencies")
        .and_then(|d| d.as_table())
        .cloned()
        .unwrap_or_default();
    let native = target_dependencies(&manifest, NATIVE_ONLY).unwrap_or_default();
    let wasm = target_dependencies(&manifest, WASM_ONLY);
    let gloo = wasm.as_ref().and_then(|t| t.get("gloo-timers"));

    assert!(
        !shared.contains_key("gloo-timers"),
        "gloo-timers is wasm-only"
    );
    assert!(
        !native.contains_key("gloo-timers"),
        "gloo-timers is wasm-only"
    );
    assert!(
        gloo.is_some(),
        "gloo-timers must be a dependency of [target.'{WASM_ONLY}'.dependencies]"
    );
    assert_eq!(
        gloo.and_then(|g| g.get("version")).and_then(|v| v.as_str()),
        Some("0.3")
    );
    assert!(
        strings(gloo, "features").iter().any(|f| f == "futures"),
        "gloo-timers needs its `futures` feature for `gloo_timers::future::sleep`"
    );
}

// ── #160: the browser glue ───────────────────────────────────────────────────

// Criterion: `web-sys` is a wasm-only direct dependency, with `Storage` for the
// `localStorage` seam. Near-miss: `web-sys` under `[dependencies]`, which
// builds for the browser just as well but drags it into the Android build.
#[test]
fn test_web_sys_is_a_wasm_only_dependency_with_storage() {
    let manifest = manifest();
    let shared = manifest
        .get("dependencies")
        .and_then(|d| d.as_table())
        .cloned()
        .unwrap_or_default();
    let native = target_dependencies(&manifest, NATIVE_ONLY).unwrap_or_default();
    let wasm = target_dependencies(&manifest, WASM_ONLY);
    let web_sys = wasm.as_ref().and_then(|t| t.get("web-sys"));

    assert!(!shared.contains_key("web-sys"), "web-sys is wasm-only");
    assert!(!native.contains_key("web-sys"), "web-sys is wasm-only");
    assert!(
        web_sys.is_some(),
        "web-sys must be a dependency of [target.'{WASM_ONLY}'.dependencies]"
    );
    assert!(
        strings(web_sys, "features").iter().any(|f| f == "Storage"),
        "the settings persist to localStorage, which needs web-sys's `Storage`"
    );
}

/// The non-comment lines of `relative`, joined. A module's unit tests live in
/// its sibling `tests.rs` (#172), so the whole file is the code that ships.
fn shipped_code(relative: &str) -> String {
    read(relative)
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The UI's shipped code, comments dropped: `src/main.rs` and every `.rs` under
/// `src/views/`, in path order. The components left `main.rs` for `views/`
/// (#171), so a check scoped to `main.rs` alone would pass on an emptied file.
/// A module's unit tests live in its sibling `tests.rs` (#172): read as UI code,
/// a test quoting a call would satisfy a presence check on its own.
fn ui_code() -> String {
    let mut files = vec!["src/main.rs".to_string()];
    files.extend(rust_files_under("src/views").into_iter().filter(|file| {
        Path::new(file)
            .file_name()
            .is_none_or(|name| name != "tests.rs")
    }));
    files
        .iter()
        .map(|file| shipped_code(file))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every `.rs` file under `relative`, recursively, as sorted paths relative to
/// the crate manifest. A missing directory yields none.
fn rust_files_under(relative: &str) -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut pending = vec![root.join(relative)];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                if let Ok(within) = path.strip_prefix(root) {
                    files.push(within.to_string_lossy().into_owned());
                }
            }
        }
    }
    files.sort();
    files
}

/// The text of `code` from the first `from` to the next `to` after it, or an
/// empty string when either is missing — which no `contains` below accepts.
fn between<'a>(code: &'a str, from: &str, to: &str) -> &'a str {
    code.find(from)
        .and_then(|start| {
            let rest = code.get(start..)?;
            rest.find(to).and_then(|end| rest.get(..end))
        })
        .unwrap_or_default()
}

// Criterion: every client syncs its backend's config through the one rule —
// push only what is pending, otherwise read (#160) — and an unpaired browser
// opens on `/settings`. Both rules are tested at runtime (`backend::sync_config`,
// `tests/browser.rs`); what no runtime test sees is where the app asks them and
// what it does with the answer. A call merely present somewhere is already
// enforced by the dead-code lint, so each check is scoped to its site.
// Near-miss: the health loop's usable transition syncing nothing, and the start
// page computed but never followed.
#[test]
fn test_app_consults_the_config_sync_and_start_page_policies() {
    let shipped = ui_code();

    let usable_again = between(
        &shipped,
        "!was_usable",
        "timer::sleep(BACKEND_HEALTH_INTERVAL)",
    );
    assert!(
        usable_again.contains("sync_backend_config("),
        "the backend becoming usable (start, reconnection) must sync its config, got {usable_again:?}"
    );

    let start = between(&shipped, "start_page(", ";");
    assert!(
        start.contains("== settings::StartPage::Settings")
            && start.contains("navigator.push(Route::AppSettingsPage"),
        "the Settings start page must navigate to the settings page, got {start:?}"
    );
}

// ── CI ───────────────────────────────────────────────────────────────────────

/// The `web` job of `.github/workflows/ci.yml`, as `job` reads it.
fn web_job() -> Vec<String> {
    job("../.github/workflows/ci.yml", "web")
}

/// The job `name` of the workflow at `relative`, comment lines dropped and
/// shell line continuations joined, one logical line per entry. Empty when the
/// job does not exist.
fn job(relative: &str, name: &str) -> Vec<String> {
    let workflow = read(relative);
    let key = format!("{name}:");
    let mut in_jobs = false;
    let mut in_job = false;
    let mut lines = Vec::new();
    for line in workflow.lines() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let top_level = !line.is_empty() && !line.starts_with(' ');
        if top_level {
            in_jobs = line.starts_with("jobs:");
            in_job = false;
            continue;
        }
        let job_key = line.starts_with("  ") && !line.starts_with("   ") && line.ends_with(':');
        if in_jobs && job_key {
            in_job = line.trim() == key;
            continue;
        }
        if in_job {
            lines.push(line.to_owned());
        }
    }
    lines
        .join("\n")
        .replace("\\\n", " ")
        .lines()
        .map(str::to_owned)
        .collect()
}

fn position(job: &[String], predicate: impl Fn(&str) -> bool) -> Option<usize> {
    job.iter().position(|line| predicate(line))
}

// Criterion: `.github/workflows/ci.yml` has a `web` job on the pinned
// toolchain (1.98.1) with the wasm target. Its clippy moved to the `quality`
// job's scripts/clippy.sh (#167), so the job no longer needs the component.
#[test]
fn test_ci_web_job_uses_the_pinned_toolchain_with_the_wasm_target() {
    let job = web_job();

    assert!(!job.is_empty(), "ci.yml must have a `web` job");
    assert!(
        position(&job, |l| l.contains("dtolnay/rust-toolchain")).is_some(),
        "the web job installs its toolchain with dtolnay/rust-toolchain"
    );
    assert!(
        position(&job, |l| l.trim() == "toolchain: 1.98.1").is_some(),
        "the web job runs the toolchain the rest of CI is pinned to"
    );
    assert!(
        position(&job, |l| l.trim_start().starts_with("targets:")
            && l.contains("wasm32-unknown-unknown"))
        .is_some(),
        "the web job installs the wasm32-unknown-unknown target"
    );
}

// Criterion: the job installs `dioxus-cli@0.7.10` through `cargo-binstall`, as
// `release.yml` does.
#[test]
fn test_ci_web_job_installs_the_pinned_dioxus_cli() {
    let job = web_job();

    assert!(
        position(&job, |l| l.contains("cargo-bins/cargo-binstall@")).is_some(),
        "the web job installs cargo-binstall"
    );
    assert!(
        position(&job, |l| l.contains("cargo binstall")
            && l.contains("dioxus-cli@0.7.10"))
        .is_some(),
        "the web job installs dioxus-cli 0.7.10 with cargo binstall"
    );
}

// Criterion: the job runs `dx build --platform web`, and no clippy of its own:
// the wasm lint runs in the `quality` job through scripts/clippy.sh (#167).
// Any mention counts — `cargo clippy`, a step running scripts/clippy.sh again,
// a `clippy (wasm)` step name, the `clippy` component nothing here uses.
// Near-miss: a web job that calls scripts/clippy.sh, which a match on
// `cargo clippy` alone accepts.
#[test]
fn test_ci_web_job_runs_the_web_build_and_no_clippy() {
    let job = web_job();
    let clippy = position(&job, |l| l.contains("clippy"));
    let build = position(&job, |l| {
        l.contains("dx build")
            && l.contains("--platform web")
            && l.contains("--package blue2th-frontend")
    });

    assert!(
        clippy.is_none(),
        "the wasm clippy runs in the quality job through scripts/clippy.sh, not here"
    );
    assert!(
        build.is_some(),
        "the web job runs dx build --platform web --package blue2th-frontend"
    );
}

// Criterion: the job holds to the workflow's top-level `permissions`.
// Near-miss: a job-level `permissions:` block — even `contents: write` — keeps
// `scripts/check-workflow-permissions.sh` green, so only this test sees it.
#[test]
fn test_ci_web_job_declares_no_permissions_of_its_own() {
    let job = web_job();

    assert!(!job.is_empty(), "ci.yml must have a `web` job");
    assert!(
        position(&job, |l| l.starts_with("    permissions:")).is_none(),
        "the web job must inherit the top-level `contents: read`, not widen it"
    );
}

// ── #161: the bundle the release ships ───────────────────────────────────────

/// Where `dx` 0.7.10 writes a release web build, and the bundle in it.
const WEB_BUILD_DIR: &str = "target/dx/blue2th-frontend/release/web";
const WEB_PUBLIC_DIR: &str = "target/dx/blue2th-frontend/release/web/public";

/// The steps of a job, as `job` reads it: each one's lines, from its `- `.
fn steps(job: &[String]) -> Vec<Vec<String>> {
    let mut steps: Vec<Vec<String>> = Vec::new();
    for line in job {
        if line.starts_with("      - ") {
            steps.push(Vec::new());
        }
        if let Some(step) = steps.last_mut() {
            step.push(line.to_owned());
        }
    }
    steps
}

/// Whether a line runs `dx build`. The option is part of the match: a step is
/// also *named* `dx build (web)`.
fn is_build(line: &str) -> bool {
    line.contains("dx build --")
}

/// The words of a shell line, quotes dropped and `|&` spelled out.
fn words(line: &str) -> Vec<String> {
    line.replace(['"', '\''], "")
        .replace("|&", "2>&1 |")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// Whether `words` holds `wanted` as consecutive entries.
fn holds(words: &[String], wanted: &[&str]) -> bool {
    words.windows(wanted.len()).any(|w| w == wanted)
}

/// The first `key: value` of a step's own lines, quotes dropped.
fn step_value(step: &[String], key: &str) -> Option<String> {
    step.iter()
        .filter_map(|line| line.trim_start().split_once(": "))
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value.trim().trim_matches(['"', '\'']).to_owned())
}

/// Every way `job` fails to build the optimised bundle and check it, in words;
/// empty when it does both.
fn bundle_build_faults(job: &[String]) -> Vec<String> {
    let mut faults = Vec::new();
    let steps = steps(job);

    let builds: Vec<&String> = job.iter().filter(|l| is_build(l)).collect();
    if builds.len() != 1 {
        faults.push(format!("expected one `dx build`, found {}", builds.len()));
        return faults;
    }
    let build = words(builds[0]);
    for wanted in [
        &["--platform", "web"][..],
        &["--package", "blue2th-frontend"][..],
        &["--release"][..],
        &["--debug-symbols", "false"][..],
        &["2>&1", "|", "tee"][..],
    ] {
        if !holds(&build, wanted) {
            faults.push(format!("the build lacks `{}`", wanted.join(" ")));
        }
    }

    // Without it the pipe's status is `tee`'s, and a failed `dx` passes.
    let pipefail = steps
        .iter()
        .find(|step| step.iter().any(|l| is_build(l)))
        .is_some_and(|step| {
            let build = position(step, is_build);
            let pipefail = position(step, |l| {
                l.trim_start()
                    .trim_start_matches("run: ")
                    .starts_with("set -")
                    && l.contains("pipefail")
            });
            matches!((pipefail, build), (Some(p), Some(b)) if p < b)
        });
    if !pipefail {
        faults.push("no `set -o pipefail` before the build in its step".to_owned());
    }

    let log = build
        .iter()
        .position(|w| w == "tee")
        .and_then(|at| build.get(at + 1));
    let check = position(job, |l| l.contains("scripts/check-web-bundle.sh"));
    match (check, position(job, is_build)) {
        (Some(check), Some(build)) if build < check => {
            let line = words(&job[check]);
            let at = line
                .iter()
                .position(|w| w.ends_with("scripts/check-web-bundle.sh"));
            let args = at.map(|at| line[at + 1..].to_vec()).unwrap_or_default();
            if args.first().map(String::as_str) != Some(WEB_PUBLIC_DIR) {
                faults.push(format!("the check reads {args:?}, not {WEB_PUBLIC_DIR}"));
            }
            if args.len() != 2 || args.get(1) != log {
                faults.push(format!(
                    "the check reads {args:?}, the build logs to {log:?}"
                ));
            }
        },
        (Some(_), _) => faults.push("the check runs before the build".to_owned()),
        (None, _) => faults.push("scripts/check-web-bundle.sh is never run".to_owned()),
    }
    if job
        .iter()
        .any(|l| l.contains("continue-on-error") || l.contains("|| true"))
    {
        faults.push("a failure is ignored".to_owned());
    }
    faults
}

// Pins `bundle_build_faults` on its own claim, one defect at a time. Near-miss:
// a pipe through `tee` with no `pipefail`, where every word a reader looks for
// is there and a failed `dx` passes.
#[test]
fn test_bundle_build_faults_sees_each_defect() {
    let good = format!(
        "      - name: dx build (web)\n        run: |\n          set -o pipefail\n          \
         dx build --platform web --package blue2th-frontend --release --debug-symbols false 2>&1 | tee dx.log\n      \
         - name: Check\n        run: scripts/check-web-bundle.sh {WEB_PUBLIC_DIR} dx.log"
    );
    let faults =
        |text: &str| bundle_build_faults(&text.lines().map(str::to_owned).collect::<Vec<String>>());
    assert_eq!(faults(&good), Vec::<String>::new());
    for (from, to) in [
        ("          set -o pipefail\n", ""),
        (" --release", ""),
        (" --debug-symbols false", ""),
        (" 2>&1", ""),
        ("/public dx.log", "/public other.log"),
        ("/public dx.log", " dx.log"),
        ("scripts/check-web-bundle.sh", "echo"),
        ("/public dx.log", "/public dx.log || true"),
    ] {
        let broken = good.replacen(from, to, 1);
        assert_ne!(broken, good, "the defect {from:?} must apply");
        assert!(!faults(&broken).is_empty(), "missed: {from:?} -> {to:?}");
    }
}

// Criterion: `Dioxus.toml` sets `[web] pre_compress = true`, without which `dx`
// writes no `.br` (observed with 0.7.10).
#[test]
fn test_dioxus_toml_precompresses_the_web_bundle() {
    let config = parse("Dioxus.toml");
    let pre_compress = config
        .get("web")
        .and_then(|web| web.get("pre_compress"))
        .and_then(|v| v.as_bool());
    assert_eq!(pre_compress, Some(true), "[web] pre_compress");
}

// Criterion: CI's `web` job builds with `--release --debug-symbols false` and
// runs the bundle check on that build and its log.
#[test]
fn test_ci_web_job_builds_the_release_bundle_and_checks_it() {
    let job = web_job();
    assert!(!job.is_empty(), "ci.yml must have a `web` job");
    assert_eq!(bundle_build_faults(&job), Vec::<String>::new());
}

/// The `web` job of `.github/workflows/release.yml`.
fn release_web_job() -> Vec<String> {
    let job = job("../.github/workflows/release.yml", "web");
    assert!(!job.is_empty(), "release.yml must have a `web` job");
    job
}

// Criterion: the release builds and checks the bundle as CI does, on the same
// pinned toolchain. The build starts from an empty output directory: `dx`
// leaves the older hashed files behind, and they would ship.
#[test]
fn test_release_web_job_builds_the_bundle_from_scratch_and_checks_it() {
    let job = release_web_job();
    assert_eq!(bundle_build_faults(&job), Vec::<String>::new());
    assert!(
        position(&job, |l| l.trim() == "toolchain: 1.98.1").is_some(),
        "the bundle ships from the toolchain its pull requests were checked with"
    );
    assert!(
        position(&job, |l| l.trim_start().starts_with("targets:")
            && l.contains("wasm32-unknown-unknown"))
        .is_some(),
        "the job installs the wasm32-unknown-unknown target"
    );

    let removal = position(&job, |l| {
        let words = words(l);
        holds(&words, &["rm", "-rf", WEB_BUILD_DIR])
    });
    let build = position(&job, is_build);
    assert!(
        matches!((removal, build), (Some(r), Some(b)) if r < b),
        "`rm -rf {WEB_BUILD_DIR}` must come before the build: {removal:?}, {build:?}"
    );
}

// Criterion: the release `web` job has a `permissions` block of its own, and it
// grants `contents: read` alone: release.yml has no top-level block to inherit.
// Near-miss: `contents: write`, which keeps
// `scripts/check-workflow-permissions.sh` green.
#[test]
fn test_release_web_job_only_reads_the_repository() {
    let job = release_web_job();
    let block = position(&job, |l| l.trim_end() == "    permissions:");
    let granted: Vec<&str> = block
        .map(|at| {
            job[at + 1..]
                .iter()
                .take_while(|l| l.starts_with("      "))
                .map(|l| l.trim())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(granted, vec!["contents: read"]);
}

/// The step of `steps` that uses the action `name`, whatever its version.
fn using<'a>(steps: &'a [Vec<String>], name: &str) -> Vec<&'a Vec<String>> {
    steps
        .iter()
        .filter(|step| step.iter().any(|l| l.contains(&format!("uses: {name}@"))))
        .collect()
}

// Criterion: the release packages the checked bundle — the `web` job uploads
// the public directory once the check has passed, and `server` waits for that
// job and downloads that artifact.
#[test]
fn test_release_server_job_packages_the_checked_bundle() {
    let web = release_web_job();
    let check = position(&web, |l| l.contains("scripts/check-web-bundle.sh"));
    let upload = position(&web, |l| l.contains("actions/upload-artifact@"));
    assert!(
        matches!((check, upload), (Some(c), Some(u)) if c < u),
        "the bundle is uploaded after its check: {check:?}, {upload:?}"
    );
    let web_steps = steps(&web);
    let uploads = using(&web_steps, "actions/upload-artifact");
    assert_eq!(uploads.len(), 1, "one artifact: {uploads:?}");
    let path = step_value(uploads[0], "path");
    assert_eq!(
        path.as_deref().map(|p| p.trim_end_matches('/')),
        Some(WEB_PUBLIC_DIR)
    );

    let server = job("../.github/workflows/release.yml", "server");
    let needs = position(&server, |l| {
        l.starts_with("    needs:")
            && l.split(|c: char| !c.is_alphanumeric())
                .any(|word| word == "web")
    });
    assert!(needs.is_some(), "the server job needs the web job");
    let server_steps = steps(&server);
    let downloads = using(&server_steps, "actions/download-artifact");
    assert_eq!(downloads.len(), 1, "one artifact: {downloads:?}");
    let name = step_value(uploads[0], "name");
    assert!(name.is_some(), "the artifact is named");
    assert_eq!(
        step_value(downloads[0], "name"),
        name,
        "the server job downloads what the web job uploaded"
    );
}

/// The body of a step's `run: |` block, one line per command.
fn run_block(step: &[String]) -> String {
    step.iter()
        .skip_while(|l| l.trim() != "run: |")
        .skip(1)
        .take_while(|l| l.trim().is_empty() || l.starts_with("          "))
        .map(|l| l.trim_start())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Runs the packaging step's own script under `dir`, a stand-in for the
/// checkout after the build and the download, and lists the tarball it makes.
fn package(dir: &Path, script: &str, downloaded: &str) -> std::io::Result<Vec<String>> {
    let write = |relative: &str| {
        let path = dir.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, relative))
    };
    for file in [
        "target/release/blue2th-server",
        "LICENSE-MIT",
        "LICENSE-APACHE",
    ] {
        write(file)?;
    }
    for file in ["index.html", "assets/a.wasm", "assets/a.wasm.br"] {
        write(&format!("{downloaded}/{file}"))?;
    }
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp)?;
    let run = std::process::Command::new("bash")
        .args(["-e", "-c", script])
        .current_dir(dir)
        .env("TMPDIR", &tmp)
        .env("VERSION", "9.9.9")
        .env("DIST", "dist/9.9.9")
        .output()?;
    if !run.status.success() {
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        return Err(std::io::Error::other(stderr));
    }
    let list = std::process::Command::new("tar")
        .arg("-tzf")
        .arg(dir.join("dist/9.9.9/blue2th-server-9.9.9-x86_64-linux-gnu.tar.gz"))
        .output()?;
    let mut files: Vec<String> = String::from_utf8_lossy(&list.stdout)
        .lines()
        .filter(|l| !l.ends_with('/'))
        .map(str::to_owned)
        .collect();
    files.sort();
    Ok(files)
}

// Criterion: the tarball holds `web/index.html` and `web/assets/…` beside the
// binary and both licences — read from an archive the workflow's own packaging
// step makes, run on stand-in files. Near-misses: `cp -r <bundle> web/` into an
// existing `web/`, which nests the bundle one level down, and a bundle copied
// beside the versioned directory, outside what a user extracts.
#[test]
fn test_release_tarball_holds_the_web_bundle_beside_the_binary() {
    let server = job("../.github/workflows/release.yml", "server");
    let steps = steps(&server);
    let packaging = steps
        .iter()
        .find(|step| step.iter().any(|l| l.contains("tar -czf")));
    assert!(packaging.is_some(), "the server job makes a tarball");
    let script = packaging.map(|s| run_block(s)).unwrap_or_default();
    assert!(
        !script.contains("${{"),
        "the script reads its values from the environment, so that it runs here"
    );

    let downloads = using(&steps, "actions/download-artifact");
    let downloaded = downloads.first().and_then(|s| step_value(s, "path"));
    assert!(downloaded.is_some(), "the bundle is downloaded to a path");
    let downloaded = downloaded.unwrap_or_default();
    assert!(
        !downloaded.contains("${{") && !downloaded.starts_with('/'),
        "a plain path in the checkout, got {downloaded:?}"
    );

    let dir = std::env::temp_dir().join(format!("blue2th-package-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files = package(&dir, &script, &downloaded);
    let _ = std::fs::remove_dir_all(&dir);
    let expected: Vec<String> = [
        "LICENSE-APACHE",
        "LICENSE-MIT",
        "blue2th-server",
        "web/assets/a.wasm",
        "web/assets/a.wasm.br",
        "web/index.html",
    ]
    .iter()
    .map(|f| format!("blue2th-server-9.9.9-x86_64-linux-gnu/{f}"))
    .collect();
    assert_eq!(files.map_err(|e| e.to_string()), Ok(expected));
}

// ── #175: the native packages CI installs ────────────────────────────────────

/// Every package the `apt-get install` lines of `job` name, options dropped,
/// sorted and deduplicated. Every such line counts, so a second install step
/// cannot slip a package past the first.
fn apt_packages(job: &[String]) -> Vec<String> {
    let mut packages: Vec<String> = job
        .iter()
        .filter_map(|line| line.split_once("apt-get install").map(|(_, rest)| rest))
        .flat_map(|rest| {
            rest.split_whitespace()
                .filter(|token| !token.starts_with('-'))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect();
    packages.sort();
    packages.dedup();
    packages
}

fn server_packages() -> Vec<String> {
    let mut packages: Vec<String> = SERVER_PACKAGES.iter().map(|p| (*p).to_owned()).collect();
    packages.sort();
    packages
}

// Pins `apt_packages` on its own claim, which the real workflows cannot reach:
// each job has a single install step. Near-miss: a reader that stops at the
// first `apt-get install`, which lets a second step slip a package past the
// set-equality checks below.
#[test]
fn test_apt_package_reader_counts_every_install_line() {
    let job = [
        "sudo apt-get update".to_owned(),
        "sudo apt-get install -y --no-install-recommends clang pkg-config".to_owned(),
        "sudo apt-get install -y libgtk-3-dev".to_owned(),
    ];

    assert_eq!(
        apt_packages(&job),
        vec![
            "clang".to_owned(),
            "libgtk-3-dev".to_owned(),
            "pkg-config".to_owned()
        ],
        "every apt-get install line counts, options dropped"
    );
}

// Criterion: the `quality` job's apt step installs exactly `pkg-config`,
// `libdbus-1-dev`, `libpipewire-0.3-dev`, `libclang-dev` and `clang`. Set
// equality: near-miss, the list with `libssl-dev` still in it, which a
// "contains the five server packages" check accepts.
#[test]
fn test_ci_quality_job_installs_only_the_server_native_packages() {
    let quality = job("../.github/workflows/ci.yml", "quality");

    assert!(!quality.is_empty(), "ci.yml must have a `quality` job");
    assert_eq!(
        apt_packages(&quality),
        server_packages(),
        "the quality job installs the server's native packages, and no renderer's"
    );
}

// Criterion: the release `server` job installs the same five packages, and its
// list stays identical to ci.yml's. Near-miss: release.yml with one extra
// package, which builds the server just as well.
#[test]
fn test_release_server_job_installs_the_same_packages_as_ci() {
    let server = job("../.github/workflows/release.yml", "server");
    let quality = job("../.github/workflows/ci.yml", "quality");

    assert!(!server.is_empty(), "release.yml must have a `server` job");
    assert_eq!(
        apt_packages(&server),
        server_packages(),
        "the release server job installs the server's native packages only"
    );
    assert_eq!(
        apt_packages(&server),
        apt_packages(&quality),
        "release.yml and ci.yml install the same list"
    );
}

// Criterion: the stale mentions of the `mobile` feature and of the GTK/WebKit
// stack are updated — the frontend manifest's dioxus comment, ci.yml's apt and
// `web` job comments, release.yml's claim that the server build resolves the
// frontend's host dependencies, pr-title.yml, and the two agent definitions.
// Each phrase is the stale claim as it stood on develop @ f4f012c; a rewording
// that keeps the claim passes, so the review still reads these comments.
#[test]
fn test_no_stale_mention_of_the_mobile_feature_or_the_gtk_stack_remains() {
    let stale = [
        ("Cargo.toml", "the crate's `mobile`"),
        (
            "../.github/workflows/ci.yml",
            "dioxus-desktop -> wry on a host build",
        ),
        (
            "../.github/workflows/ci.yml",
            "dx drops the `mobile` default",
        ),
        (
            "../.github/workflows/release.yml",
            "resolves the mobile crate's host",
        ),
        ("../.github/workflows/pr-title.yml", "GTK/WebKit"),
        (
            "../.claude/agents/tdd-test-writer.md",
            "Dioxus 0.7 `mobile`",
        ),
        (
            "../.claude/agents/tdd-implementer.md",
            "Dioxus 0.7 `mobile`",
        ),
    ];
    let found: Vec<(&str, &str)> = stale
        .into_iter()
        .filter(|(file, phrase)| read(file).contains(phrase))
        .collect();

    assert!(
        found.is_empty(),
        "these still describe the `mobile` feature or the GTK/WebKit stack: {found:?}"
    );
}

// ── #196: the native TLS client ──────────────────────────────────────────────

/// Every `reqwest` feature that selects a TLS backend or a certificate store.
/// Observed in reqwest 0.12.28's `Cargo.toml` (`~/.cargo/registry`, read
/// 2026-10-25). Only `rustls-tls-manual-roots-no-provider` is wanted: rustls,
/// no root store (the backend is trusted by its pin), and no provider of its
/// own, so `ring` is the one the app chooses.
const REQWEST_TLS_FEATURES: [&str; 12] = [
    "default-tls",
    "native-tls",
    "native-tls-alpn",
    "native-tls-vendored",
    "rustls-tls",
    "rustls-tls-manual-roots",
    "rustls-tls-manual-roots-no-provider",
    "rustls-tls-native-roots",
    "rustls-tls-native-roots-no-provider",
    "rustls-tls-no-provider",
    "rustls-tls-webpki-roots",
    "rustls-tls-webpki-roots-no-provider",
];

/// Whether `entry` turns its crate's default features off.
fn default_features_off(entry: Option<&toml::Value>) -> bool {
    entry
        .and_then(|e| e.get("default-features"))
        .and_then(toml::Value::as_bool)
        == Some(false)
}

// Criterion: the browser build keeps `reqwest` without TLS — the browser does
// the TLS behind `fetch`. The shared line, which wasm compiles, names no TLS
// feature and keeps the defaults off (they hold `default-tls`).
#[test]
fn test_the_shared_reqwest_names_no_tls_feature() {
    let manifest = manifest();
    let shared = manifest.get("dependencies").and_then(|d| d.get("reqwest"));
    assert!(shared.is_some(), "reqwest must stay a shared dependency");
    assert!(
        default_features_off(shared),
        "the shared reqwest must keep `default-features = false`"
    );
    let tls: Vec<String> = strings(shared, "features")
        .into_iter()
        .filter(|f| REQWEST_TLS_FEATURES.contains(&f.as_str()))
        .collect();
    assert_eq!(tls, Vec::<String>::new(), "no TLS feature may reach wasm");
}

// Criterion: on native targets `reqwest` speaks rustls with no provider of its
// own — `rustls-tls-manual-roots-no-provider` and no other TLS feature.
// Near-miss: `rustls-tls`, which works just as well and brings webpki's root
// store, which a pinned client never consults.
#[test]
fn test_native_reqwest_uses_rustls_with_no_provider_of_its_own() {
    let manifest = manifest();
    let native = target_dependencies(&manifest, NATIVE_ONLY);
    let reqwest = native.as_ref().and_then(|t| t.get("reqwest"));
    assert!(
        reqwest.is_some(),
        "reqwest must be a dependency of [target.'{NATIVE_ONLY}'.dependencies]"
    );
    assert!(
        default_features_off(reqwest),
        "the native reqwest must keep `default-features = false`"
    );
    let tls: Vec<String> = strings(reqwest, "features")
        .into_iter()
        .filter(|f| REQWEST_TLS_FEATURES.contains(&f.as_str()))
        .collect();
    assert_eq!(tls, vec!["rustls-tls-manual-roots-no-provider".to_string()]);
}

// Criterion: `rustls` is a native-only dependency on the `ring` provider, its
// defaults off — they hold `aws_lc_rs`. Near-miss: `rustls = "0.23"` with the
// defaults, which compiles, works, and links aws-lc.
#[test]
fn test_native_rustls_is_on_ring_only() {
    let manifest = manifest();
    let shared = manifest
        .get("dependencies")
        .and_then(|d| d.as_table())
        .cloned()
        .unwrap_or_default();
    assert!(
        !shared.contains_key("rustls"),
        "rustls must not reach the browser build"
    );
    let native = target_dependencies(&manifest, NATIVE_ONLY);
    let rustls = native.as_ref().and_then(|t| t.get("rustls"));
    assert!(
        rustls.is_some(),
        "rustls must be a dependency of [target.'{NATIVE_ONLY}'.dependencies]"
    );
    assert!(
        default_features_off(rustls),
        "rustls must keep `default-features = false`: its defaults bring aws_lc_rs"
    );
    let features = strings(rustls, "features");
    assert!(
        features.iter().any(|f| f == "ring"),
        "rustls must enable `ring`, got {features:?}"
    );
    let other_providers: Vec<&String> = features
        .iter()
        .filter(|f| matches!(f.as_str(), "aws_lc_rs" | "aws-lc-rs" | "fips"))
        .collect();
    assert_eq!(other_providers, Vec::<&String>::new());
}

/// The crate names of `cargo tree -p blue2th-frontend` for the host, offline,
/// over `edges`. A command that fails fails the assertion here.
fn frontend_tree(edges: &str) -> Vec<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = std::process::Command::new(cargo)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "tree",
            "--offline",
            "-p",
            "blue2th-frontend",
            "-e",
            edges,
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output();
    assert!(
        output.as_ref().is_ok_and(|o| o.status.success()),
        "cargo tree must run offline on the host tree: {output:?}"
    );
    let stdout = output.map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
        .collect()
}

// Criterion: the app's own build (normal edges) carries rustls on `ring`, and
// no other TLS stack nor `aws_lc_rs` anywhere in what `cargo test` compiles —
// the behavioural proof behind the manifest checks, which also catches one
// arriving through another dependency.
#[test]
fn test_the_frontend_tree_has_rustls_on_ring_and_no_other_tls_stack() {
    let normal = frontend_tree("normal");
    let missing: Vec<&str> = ["rustls", "ring"]
        .into_iter()
        .filter(|wanted| !normal.iter().any(|c| c == wanted))
        .collect();
    assert_eq!(
        missing,
        Vec::<&str>::new(),
        "the app's build must carry rustls and ring"
    );

    let everything = frontend_tree("normal,build,dev");
    let forbidden: Vec<&String> = everything
        .iter()
        .filter(|c| {
            matches!(
                c.as_str(),
                "aws-lc-rs"
                    | "aws-lc-sys"
                    | "aws-lc-fips-sys"
                    | "native-tls"
                    | "openssl"
                    | "openssl-sys"
                    | "hyper-tls"
            )
        })
        .collect();
    assert_eq!(forbidden, Vec::<&String>::new());
}

// Criterion (#197): the wasm build keeps `POST /api/pair` and does not
// compile the `pake` feature — only the native target table enables it on
// `blue2th-proto`; the shared line, which wasm compiles, does not, no wasm
// table does, and the feature is not one of the proto's defaults (which
// would bring it through the shared line anyway).
#[test]
fn test_the_pake_feature_reaches_the_native_build_only() {
    let manifest = manifest();
    let shared = manifest
        .get("dependencies")
        .and_then(|d| d.get("blue2th-proto"));
    assert!(shared.is_some(), "blue2th-proto stays a shared dependency");
    assert!(
        !strings(shared, "features").iter().any(|f| f == "pake"),
        "the shared blue2th-proto must not enable `pake`"
    );

    let native = target_dependencies(&manifest, NATIVE_ONLY);
    let native_proto = native.as_ref().and_then(|t| t.get("blue2th-proto"));
    assert!(
        strings(native_proto, "features")
            .iter()
            .any(|f| f == "pake"),
        "[target.'{NATIVE_ONLY}'.dependencies] must enable blue2th-proto's `pake`"
    );

    let wasm = target_dependencies(&manifest, WASM_ONLY);
    let wasm_proto = wasm.as_ref().and_then(|t| t.get("blue2th-proto"));
    assert!(
        !strings(wasm_proto, "features").iter().any(|f| f == "pake"),
        "no wasm table may enable `pake`"
    );

    let proto = parse("../blue2th-proto/Cargo.toml");
    assert!(
        feature(&proto, "pake").is_some(),
        "blue2th-proto declares the `pake` feature"
    );
    assert!(
        !feature(&proto, "default")
            .unwrap_or_default()
            .iter()
            .any(|f| f == "pake"),
        "`pake` must not be a default feature of blue2th-proto"
    );
}
