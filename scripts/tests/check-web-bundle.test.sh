#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# Contract of scripts/check-web-bundle.sh <public dir> <dx log> (#161): whether
# a release `dx build --platform web` is fit to ship. Exit 0 when it is. Exit 1
# with the cause on stderr when `dx` logged `wasm-opt failed` (it exits 0 all
# the same), a `.wasm` still holds DWARF, `index.html` is missing or empty,
# `assets/` holds no `.wasm`, or a file under `assets/` has no `.br` or an empty
# one. Exit 2 when the check could not run.
# Sourced by scripts/tests/run.sh; each test_* runs in its own subshell.

script="$SCRIPTS_DIR/check-web-bundle.sh"

# File names of a release bundle: dx 0.7.10, rustc 1.98.1, local bundle of
# 2026-10-22. Each file under assets/ has its .br; index.html has none.
WASM="blue2th-frontend_bg-dxhbcb533d78849df29.wasm"
JS="blue2th-frontend-dxh796af1a4f6644a8e.js"
SVG="bluetooth-dxhb077ec45403a5b9c.svg"
CSS="tailwind-dxh1d9637b865d99f5.css"
MAIN_CSS="main-dxh46cf681fad3538be.css"

# write_wasm <path> [section]: bytes grep takes for binary (the wasm magic, a
# NUL, invalid UTF-8) around an optional section name. `debug_info` without its
# dot is always there: only the section name counts.
write_wasm() {
    printf '\0asm\1\0\0\0\xff\xfe debug_info %s \0\xff' "${2:-}" >"$1"
}

# make_bundle: a good bundle in $tmp/public and its log in $tmp/dx.log. The log
# mentions wasm-opt without a failure; its lines are made up.
make_bundle() {
    public="$tmp/public"
    log="$tmp/dx.log"
    mkdir -p "$public/assets"
    cp "$REPO_ROOT/blue2th-server/tests/fixtures/web_bundle/index.html" "$public/index.html"
    write_wasm "$public/assets/$WASM"
    local name
    for name in "$JS" "$SVG" "$CSS" "$MAIN_CSS"; do
        echo "content of $name" >"$public/assets/$name"
    done
    for name in "$WASM" "$JS" "$SVG" "$CSS" "$MAIN_CSS"; do
        echo "brotli of $name" >"$public/assets/$name.br"
    done
    printf '%s\n' "INFO Running wasm-opt" "INFO Client build completed successfully!" >"$log"
}

# assert_could_not_run <command...>: exit status exactly 2.
assert_could_not_run() {
    run "$@"
    assert_eq 2 "$status" "exit status of: $* (stderr: $stderr)"
}

# Criterion: a good bundle exits 0.
test_web_bundle_accepts_a_good_bundle() {
    make_bundle
    assert_succeeds "$script" "$public" "$log"
}

# Criterion, guard ("the two checks are independent"): `wasm-opt failed` in the
# log is refused although every file is clean. The lines are those of a release
# build without `--debug-symbols false` (dx 0.7.10, rustc 1.98.1, 2026-12-27),
# which exited 0; only `wasm-opt failed` is matched.
test_web_bundle_refuses_a_failed_wasm_opt() {
    make_bundle
    printf '%s\n' \
        " 38.06s ERROR wasm-opt failed with status code signal: 6 (SIGABRT) (core dumped)" \
        "stderr: " \
        "stdout: compile unit size was incorrect (this may be an unsupported version of DWARF)" >>"$log"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "wasm-opt failed" "refusal"
}

# Criterion, guard (the same, the other way): a `.wasm` with a debug section is
# refused although the log is clean — for each section name a debug build
# carries (read on 2026-12-24 on the local debug bundle).
test_web_bundle_refuses_each_debug_section() {
    make_bundle
    local section
    for section in .debug_abbrev .debug_info .debug_line .debug_loc .debug_ranges .debug_str; do
        write_wasm "$public/assets/$WASM" "$section"
        assert_fails "$script" "$public" "$log"
        assert_contains "$stderr" ".debug_" "refusal of $section"
        assert_contains "$stderr" "$WASM" "refusal of $section"
    done
}

# Criterion: "a `.wasm`" is any of them — a second one in assets/, or one
# elsewhere in the bundle, where a debug build puts it. The first is clean.
test_web_bundle_refuses_a_debug_section_in_any_wasm() {
    make_bundle
    write_wasm "$public/assets/zz.wasm" .debug_info
    echo "brotli" >"$public/assets/zz.wasm.br"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "zz.wasm" "refusal"

    rm "$public/assets/zz.wasm" "$public/assets/zz.wasm.br"
    mkdir "$public/wasm"
    write_wasm "$public/wasm/app.wasm" .debug_info
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "app.wasm" "refusal"
}

# Criterion: a missing `index.html` and an empty one are both refused.
test_web_bundle_refuses_a_missing_or_empty_index() {
    make_bundle
    : >"$public/index.html"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "index.html" "refusal of an empty index"
    rm "$public/index.html"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "index.html" "refusal of a missing index"
}

# Criterion, guard: a bundle without a `.wasm` in assets/ is refused, though
# "no .wasm has a debug section" holds. Near-misses: the `.wasm.br` left
# alone, and a `.wasm` outside assets/.
test_web_bundle_refuses_assets_without_a_wasm() {
    make_bundle
    rm "$public/assets/$WASM"
    mkdir "$public/wasm"
    write_wasm "$public/wasm/app.wasm"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" ".wasm" "refusal"

    rm -r "$public/assets"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "assets" "refusal without assets/"
}

# Criterion: every file under assets/ needs its `.br` — each kind in turn, and
# one in a subdirectory, whose name holds a space.
test_web_bundle_refuses_a_file_without_its_br() {
    make_bundle
    local name
    for name in "$WASM" "$JS" "$SVG" "$CSS" "$MAIN_CSS"; do
        mv "$public/assets/$name.br" "$tmp/aside"
        assert_fails "$script" "$public" "$log"
        assert_contains "$stderr" "$name" "refusal without $name.br"
        mv "$tmp/aside" "$public/assets/$name.br"
    done
    mkdir "$public/assets/fonts"
    echo "font" >"$public/assets/fonts/a font.woff2"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "a font.woff2" "refusal in a subdirectory"
}

# Criterion: an empty `.br` is refused as a missing one: the browser would get
# an empty file.
test_web_bundle_refuses_an_empty_br() {
    make_bundle
    : >"$public/assets/$JS.br"
    assert_fails "$script" "$public" "$log"
    assert_contains "$stderr" "$JS" "refusal"
}

# Criterion: exit 2, not a verdict, when the directory or the log is not there.
test_web_bundle_missing_inputs_could_not_run() {
    make_bundle
    assert_could_not_run "$script" "$tmp/absent" "$log"
    assert_contains "$stderr" "$tmp/absent" "message"
    assert_could_not_run "$script" "$public" "$tmp/absent.log"
    assert_contains "$stderr" "$tmp/absent.log" "message"
    # Something is at each path, and it is not what the check reads.
    assert_could_not_run "$script" "$log" "$log"
    assert_could_not_run "$script" "$public" "$public"
}

# Criterion ("a check that could not run never reads as a pass"): an empty log
# is exit 2. `dx` always prints something, so nothing was captured, and "holds
# no `wasm-opt failed`" is true of it.
test_web_bundle_empty_log_could_not_run() {
    make_bundle
    : >"$log"
    assert_could_not_run "$script" "$public" "$log"
    assert_contains "$stderr" "$log" "message"
}

# Criterion: exit 2 when an argument is missing or empty. Near-miss: an empty
# directory, which makes every path absolute from the root.
test_web_bundle_missing_or_empty_arguments_could_not_run() {
    make_bundle
    assert_could_not_run "$script"
    assert_could_not_run "$script" "$public"
    assert_could_not_run "$script" "" "$log"
    assert_could_not_run "$script" "$public" ""
}

# Criterion ("a check that could not run never reads as a pass"): a log or a
# `.wasm` that exists and cannot be read is exit 2. Near-miss: `if grep …`,
# which takes grep's own failure for "not found", so for a clean file. Root
# reads any mode, so there is nothing to show as root.
test_web_bundle_unreadable_inputs_could_not_run() {
    make_bundle
    if [[ "$EUID" -eq 0 ]]; then
        echo "skipped: root reads every file"
        return 0
    fi
    chmod 000 "$log"
    assert_could_not_run "$script" "$public" "$log"
    chmod 600 "$log"
    chmod 000 "$public/assets/$WASM"
    assert_could_not_run "$script" "$public" "$log"
}

# Criterion (the same): a subdirectory that cannot be listed is exit 2. What it
# holds is unknown, and `find` still lists the rest. Near-miss: find's status
# dropped by the process substitution, which leaves a good bundle.
test_web_bundle_unlistable_directory_could_not_run() {
    make_bundle
    if [[ "$EUID" -eq 0 ]]; then
        echo "skipped: root lists every directory"
        return 0
    fi
    mkdir "$public/assets/locked"
    chmod 000 "$public/assets/locked"
    run "$script" "$public" "$log"
    # Restored before the assertion, or the runner could not clean $tmp up.
    chmod 700 "$public/assets/locked"
    assert_eq 2 "$status" "exit status (stderr: $stderr)"
}
