#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# check-web-bundle.sh <public dir> <dx log>: whether the output of a release
# `dx build --platform web` is fit to ship (#161). <dx log> is what that build
# printed, stdout and stderr.
#
# `dx`'s own exit code does not say so: 0.7.10 exits 0 after `wasm-opt` failed,
# and leaves an unoptimised `.wasm` behind. Two checks look for that, and
# neither covers the other: the line in the log, and DWARF still in a `.wasm`,
# which is what made `wasm-opt` fail. A `.wasm` that `dx` never tried to
# optimise passes both.
#
# Every file under assets/ needs its `.br`: without `[web] pre_compress` the
# backend would serve the plain files, and nothing would say why it is slow.
#
# Exit codes: 0 fit to ship, 1 at least one defect, each named on stderr, 2 the
# check could not run (a missing or unreadable input, an empty log).
set -euo pipefail

# Section names are matched as bytes: a `.wasm` is not text in any encoding.
export LC_ALL=C

could_not_run() {
    echo "check-web-bundle.sh: $*" >&2
    exit 2
}

if [[ $# -ne 2 || -z "$1" || -z "$2" ]]; then
    could_not_run "usage: check-web-bundle.sh <public dir> <dx log>"
fi
public="$1"
log="$2"

[[ -d "$public" ]] || could_not_run "no such directory: $public"
[[ -f "$log" ]] || could_not_run "no such file: $log"
# `dx` always prints something, so an empty log is a build nobody captured.
[[ -s "$log" ]] || could_not_run "empty log: $log"

faulty=0
fault() {
    echo "check-web-bundle.sh: $*" >&2
    faulty=1
}

# holds <text> <file>: whether <file> holds <text>, byte for byte. grep's own
# failure (status 2) is no answer, and a bare `if grep` would take it for "no".
holds() {
    local status=0
    grep -a -q -F -e "$1" -- "$2" || status=$?
    [[ $status -le 1 ]] || could_not_run "cannot read $2"
    return "$status"
}

if holds "wasm-opt failed" "$log"; then
    fault "the build logged 'wasm-opt failed', so its .wasm is not optimised"
fi

[[ -f "$public/index.html" && -s "$public/index.html" ]] \
    || fault "$public/index.html is missing or empty"

# list <dir> [find test...]: fills `files` with every match under <dir>. `wait`
# recovers find's status, which a process substitution otherwise drops: a
# subdirectory it could not read is not an empty one.
list() {
    local dir="$1"
    shift
    mapfile -d '' -t files < <(find "$dir" ! -type d "$@" -print0)
    wait "$!" || could_not_run "cannot list $dir"
}

list "$public" -name '*.wasm'
for wasm in "${files[@]}"; do
    if holds ".debug_" "$wasm"; then
        fault "$wasm still holds debug sections (.debug_*): build with --debug-symbols false"
    fi
done

assets="$public/assets"
if [[ -d "$assets" ]]; then
    list "$assets" -name '*.wasm'
    [[ ${#files[@]} -gt 0 ]] || fault "no .wasm under $assets"
    list "$assets" ! -name '*.br'
    for file in "${files[@]}"; do
        [[ -f "$file.br" && -s "$file.br" ]] || fault "$file.br is missing or empty"
    done
else
    fault "no assets directory, so no .wasm: $assets"
fi

exit "$faulty"
