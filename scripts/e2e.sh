#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# e2e.sh [playwright arguments]: the browser frontend, served by the real
# blue2th-server, driven in a headless Chromium (#49). The CI `e2e` job runs this
# same script.
#
# Everything runs in one container without network and without any socket of the
# host, so it reaches neither the speakers, nor the pairing, nor the network of
# the PC it runs on. The binary is built here and mounted there: the host's glibc
# must not be newer than the image's (e2e/stack/Containerfile).
#
# E2E_WEB_DIR: a browser bundle to serve instead of building one. That is how CI
# tests the bundle its `web` job built.
#
# On a failure, target/e2e/ holds the scenario's trace, a screenshot and the log
# of each part. Exit codes: 0 every scenario passed, 2 something needed is missing
# (checked before any build), otherwise the failing command's own.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

IMAGE=localhost/blue2th-e2e
RESULTS="$REPO_ROOT/target/e2e"
# Fixed, or a target directory set in the environment would leave an old binary
# under test.
export CARGO_TARGET_DIR="$REPO_ROOT/target"

missing() {
    echo "e2e.sh: $1" >&2
    exit 2
}

command -v podman >/dev/null 2>&1 || missing "podman not found on PATH"
if [[ -n "${E2E_WEB_DIR+set}" ]]; then
    # Set but empty is refused like a wrong path: it means a caller lost it.
    [[ -n "$E2E_WEB_DIR" && -s "$E2E_WEB_DIR/index.html" ]] \
        || missing "E2E_WEB_DIR: no index.html in '$E2E_WEB_DIR'"
    web="$(cd "$E2E_WEB_DIR" && pwd)"
else
    command -v dx >/dev/null 2>&1 \
        || missing "dx not found on PATH; it builds the browser bundle (or set E2E_WEB_DIR)"
    web="$CARGO_TARGET_DIR/dx/blue2th-frontend/release/web/public"
fi

echo "--- e2e: server"
cargo build -p blue2th-server

if [[ -z "${E2E_WEB_DIR+set}" ]]; then
    echo "--- e2e: browser bundle"
    # As in ci.yml: dx leaves old hashed files behind, and exits 0 after
    # `wasm-opt` failed, so its log is checked.
    rm -rf "$(dirname "$web")"
    mkdir -p "$CARGO_TARGET_DIR"
    dx build --platform web --package blue2th-frontend --release --debug-symbols false 2>&1 \
        | tee "$CARGO_TARGET_DIR/dx-web.log"
    scripts/check-web-bundle.sh "$web" "$CARGO_TARGET_DIR/dx-web.log"
fi

echo "--- e2e: container image"
previous="$(podman image inspect --format '{{.Id}}' "$IMAGE" 2>/dev/null || true)"
podman build --quiet --tag "$IMAGE" --file e2e/stack/Containerfile e2e
# More than 1 GB each: the image this build replaced is not left behind.
if [[ -n "$previous" && "$previous" != "$(podman image inspect --format '{{.Id}}' "$IMAGE")" ]]; then
    podman image rm "$previous" >/dev/null || true
fi

echo "--- e2e: scenarios"
mkdir -p "$RESULTS"
terminal=()
[[ -t 0 && -t 1 ]] && terminal=(--interactive --tty)
# `label=disable`: with SELinux, the container could not read the mounts, and
# relabelling the checkout for it would outlive the run.
exec podman run --rm "${terminal[@]}" \
    --network none \
    --tmpfs /run \
    --shm-size 1g \
    --security-opt label=disable \
    --volume "$REPO_ROOT/e2e/playwright.config.ts:/e2e/playwright.config.ts:ro" \
    --volume "$REPO_ROOT/e2e/stack:/e2e/stack:ro" \
    --volume "$REPO_ROOT/e2e/tests:/e2e/tests:ro" \
    --volume "$RESULTS:/e2e/results" \
    --volume "$CARGO_TARGET_DIR/debug/blue2th-server:/usr/local/bin/blue2th-server:ro" \
    --volume "$web:/web:ro" \
    "$IMAGE" node_modules/.bin/playwright test "$@"
