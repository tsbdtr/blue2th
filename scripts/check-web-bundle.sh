#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
#
# Stub (#161, red phase): exits 3, a code outside the script's contract, so
# that no test of scripts/tests/check-web-bundle.test.sh passes on it.
set -euo pipefail

echo "check-web-bundle.sh: not written yet" >&2
exit 3
