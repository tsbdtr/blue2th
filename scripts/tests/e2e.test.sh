#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# Contract of scripts/e2e.sh (#49): what it needs is checked before anything is
# built (exit 2), a failed build stops it, and the container it starts has no
# network and no socket of the host. Its exit code is the scenarios'.
# Sourced by scripts/tests/run.sh; each test_* runs in its own subshell.
#
# `cargo`, `dx` and `podman` are fakes, alone on PATH with the few system tools
# the script calls: nothing is built and no container starts. Each appends its
# argv to $tmp/calls.log. The script is copied to a repository of its own in
# $tmp, since it writes under target/.

# make_repo: the script and what it reads, in $tmp/repo.
make_repo() {
    repo="$tmp/repo"
    mkdir -p "$repo/scripts" "$repo/web" "$tmp/bin"
    cp "$SCRIPTS_DIR/e2e.sh" "$repo/scripts/e2e.sh"
    printf '#!/usr/bin/env bash\nexit 0\n' >"$repo/scripts/check-web-bundle.sh"
    chmod +x "$repo/scripts/check-web-bundle.sh"
    echo '<html>' >"$repo/web/index.html"
    local tool
    for tool in bash cat dirname env mkdir rm tee; do
        ln -s "$(command -v "$tool")" "$tmp/bin/$tool"
    done
    for tool in cargo dx podman; do install_fake "$tool"; done
    : >"$tmp/calls.log"
}

# install_fake <program>: logs its argv, one call per line, every argument in
# angle brackets. Exits with the content of $tmp/<program>-<first argument>-exit
# when that file exists, 0 otherwise.
install_fake() {
    cat >"$tmp/bin/$1" <<'FAKE'
#!/usr/bin/env bash
name="${0##*/}"
{ printf '%s' "$name"; printf ' <%s>' "$@"; printf '\n'; } >>"$FAKE_DIR/calls.log"
[[ "$*" == "image inspect"* ]] && echo "image-id"
code="$FAKE_DIR/$name-$1-exit"
[[ -f "$code" ]] && exit "$(cat "$code")"
exit 0
FAKE
    chmod +x "$tmp/bin/$1"
}

# e2e <args...>: the script, with only the fakes and $tmp/bin on PATH.
e2e() {
    env -i PATH="$tmp/bin" HOME="$tmp" FAKE_DIR="$tmp" "${e2e_env[@]}" \
        "$tmp/bin/bash" "$repo/scripts/e2e.sh" "$@"
}
e2e_env=()

calls() { cat "$tmp/calls.log"; }

run_call() { grep '^podman <run>' "$tmp/calls.log" || true; }

assert_missing() {
    local what="$1"
    run e2e
    assert_eq 2 "$status" "exit status without $what (stderr: $stderr)"
    assert_contains "$stderr" "$what" "message"
    assert_eq "" "$(calls)" "programs called before the refusal"
}

test_e2e_without_podman_stops_before_any_build() {
    make_repo
    rm "$tmp/bin/podman"
    assert_missing podman
}

test_e2e_without_dx_stops_before_any_build() {
    make_repo
    rm "$tmp/bin/dx"
    assert_missing dx
}

# Guard: a path that is given but wrong must not fall back to building a bundle.
# The empty one is what a lost variable looks like in a workflow.
test_e2e_refuses_a_given_bundle_that_is_not_one() {
    make_repo
    mkdir "$tmp/empty"
    local dir
    for dir in "" "$tmp/empty" "$tmp/absent"; do
        e2e_env=("E2E_WEB_DIR=$dir")
        assert_missing "E2E_WEB_DIR"
    done
}

test_e2e_with_a_given_bundle_needs_no_dx_and_serves_that_bundle() {
    make_repo
    rm "$tmp/bin/dx"
    e2e_env=("E2E_WEB_DIR=$repo/web")
    assert_succeeds e2e
    assert_contains "$(run_call)" "<$repo/web:/web:ro>" "container call"
}

test_e2e_builds_the_bundle_it_serves() {
    make_repo
    assert_succeeds e2e
    assert_contains "$(calls)" "dx <build> <--platform> <web>" "calls"
    assert_contains "$(run_call)" "<$repo/target/dx/blue2th-frontend/release/web/public:/web:ro>" "container call"
}

test_e2e_ignores_a_target_directory_from_the_environment() {
    make_repo
    e2e_env=("CARGO_TARGET_DIR=$tmp/elsewhere")
    assert_succeeds e2e
    assert_contains "$(run_call)" "<$repo/target/debug/blue2th-server:/usr/local/bin/blue2th-server:ro>" "container call"
}

# Each build that fails stops the run: the scenarios would drive an old binary,
# an old bundle or an old image.
test_e2e_runs_no_scenario_after_a_failed_build() {
    local step
    for step in cargo-build dx-build podman-build; do
        rm -rf "${tmp:?}/repo" "$tmp/bin" "$tmp"/*-exit
        make_repo
        echo 7 >"$tmp/$step-exit"
        run e2e
        assert_eq 7 "$status" "exit status after a failed $step"
        assert_eq "" "$(run_call)" "container started after a failed $step"
    done
}

test_e2e_refused_bundle_runs_no_scenario() {
    make_repo
    printf '#!/usr/bin/env bash\nexit 1\n' >"$repo/scripts/check-web-bundle.sh"
    assert_fails e2e
    assert_eq "" "$(run_call)" "container started on a refused bundle"
}

test_e2e_exits_with_the_scenarios_status() {
    make_repo
    echo 1 >"$tmp/podman-run-exit"
    assert_fails e2e
}

test_e2e_passes_its_arguments_to_playwright() {
    make_repo
    assert_succeeds e2e -g "lost speaker"
    assert_contains "$(run_call)" "<test> <-g> <lost speaker>" "container call"
}

# Guard: the container is what keeps the scenarios off the developer's own
# speakers. Every mount comes from the repository, so no socket of the session
# (PipeWire, D-Bus) can be among them.
test_e2e_container_reaches_nothing_of_the_host() {
    make_repo
    assert_succeeds e2e
    local call mounts
    call="$(run_call)"
    assert_contains "$call" "<--network> <none>" "container call"
    mounts="$(grep -oE '<--volume> <[^>]*>' <<<"$call" | sed 's/^<--volume> <//')"
    [[ -n "$mounts" ]] || fail "no mount read from: $call"
    assert_eq "" "$(grep -v "^$repo/" <<<"$mounts" || true)" "mounts from outside the repository"
    assert_eq "" "$(grep -oE '<--(privileged|cap-add|device|ipc|pid)[^>]*>' <<<"$call" || true)" "extra rights"
}
