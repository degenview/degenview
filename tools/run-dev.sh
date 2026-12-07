#!/bin/sh
# Build and run the app with a stable code signature, so macOS keeps Keychain access across
# rebuilds.
#
# `cargo run` leaves the binary ad-hoc signed on macOS. The Keychain ties an item's access to the
# caller's code signature, and an ad-hoc signature changes with every build, so every rebuild looks
# like a different app and asks for the login password again. Signing each build with the same
# identity (an Apple Development or Developer ID Application certificate) keeps the signature's
# designated requirement stable: the first "Always Allow" then survives later rebuilds.
#
# The identity is $DEGENVIEW_CODESIGN_IDENTITY, else the first Apple Development identity in the
# keychain, else the first Developer ID Application identity. No entitlements are added: the app-only
# Keychain items work this way; the shared webhook group used by the background alert agent needs
# provisioning profiles and is not part of a plain development run.
#
# Extra arguments go to `cargo build`, and `--release` builds the release binary. Set
# DEGENVIEW_DEV_SIGN_ONLY=1 to build and sign without starting the app.
set -eu

cd "$(dirname "$0")/.."

identity="${DEGENVIEW_CODESIGN_IDENTITY:-}"
if [ -z "$identity" ]; then
    identity=$(security find-identity -v -p codesigning 2>/dev/null \
        | sed -n 's/.*"\(Apple Development: .*\)"/\1/p' \
        | head -n 1)
fi
if [ -z "$identity" ]; then
    identity=$(security find-identity -v -p codesigning 2>/dev/null \
        | sed -n 's/.*"\(Developer ID Application: .*\)"/\1/p' \
        | head -n 1)
fi
if [ -z "$identity" ]; then
    echo "No stable code-signing identity found." >&2
    echo "Set DEGENVIEW_CODESIGN_IDENTITY to an Apple Development or Developer ID Application identity," >&2
    echo "or run with DEGENVIEW_NO_KEYCHAIN=1 to keep secrets in memory for the session." >&2
    security find-identity -v -p codesigning >&2 || true
    exit 1
fi

profile=debug
for arg in "$@"; do
    [ "$arg" = "--release" ] && profile=release
done

CARGO_BIN="${CARGO_BIN:-cargo}"
"$CARGO_BIN" build --bin degenview "$@"
codesign --force --sign "$identity" --timestamp=none "target/$profile/degenview"
echo "Signed target/$profile/degenview with $identity"

[ -n "${DEGENVIEW_DEV_SIGN_ONLY:-}" ] && exit 0
exec "target/$profile/degenview"
