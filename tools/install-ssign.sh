#!/usr/bin/env bash
# Builds the Windows code signer, ssign, into <dir>/bin.
#
#   tools/install-ssign.sh <dir>
#
# ssign (https://github.com/Le-Syl21/ssign, unofficial, not Certum's) signs with the Certum SimplySign
# cloud certificate and reads the TOTP seed, so the version is pinned here and was read before use.
# Read the new source before raising it (docs/agent-guides/releases-updates.md, "Windows signing").
# Run it in a job with no secrets: it compiles third-party code.
set -euo pipefail

SSIGN_VERSION="0.1.13"

dir="${1:?usage: install-ssign.sh <dir>}"
# `--locked` takes ssign's own reviewed Cargo.lock; a published crate version cannot change.
cargo install ssign --version "=${SSIGN_VERSION}" --locked --root "$dir"
