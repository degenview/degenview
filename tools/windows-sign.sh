#!/usr/bin/env bash
# Signs the Windows release and packages it: the exe, the portable zip, the installer and the
# uninstaller inside it. Writes dist/DegenView-<tag>-windows-{x64,arm64}{.zip,-setup.exe}.
#
#   tools/windows-sign.sh <tag> <x64 degenview.exe> <arm64 degenview.exe>
#
# Runs in Git Bash on a Windows runner with Inno Setup and ssign installed. ssign reads CERTUM_EMAIL,
# CERTUM_OTP and CERTUM_CERT_SERIAL from the environment; SSIGN names its executable.
# One run signs both CPUs: a one-time code works once, and ssign keeps the login for the next file.
set -euo pipefail

usage="usage: windows-sign.sh <tag> <x64-exe> <arm64-exe>"
tag="${1:?$usage}"
x64="$(realpath "${2:?$usage}")"
arm64="$(realpath "${3:?$usage}")"
: "${SSIGN:?path to ssign.exe}"
for name in CERTUM_EMAIL CERTUM_OTP CERTUM_CERT_SERIAL; do
  [ -n "${!name:-}" ] || { echo "error: $name is not set" >&2; exit 1; }
done

cd "$(dirname "$0")/.."
ssign="$(cygpath -w "$(realpath "$SSIGN")")"
# The cached login token is good for 20 minutes; leave none behind.
trap 'rm -rf "${XDG_RUNTIME_DIR:-$HOME/.cache}/ssign"' EXIT

"$ssign" "$(cygpath -w "$x64")" "$(cygpath -w "$arm64")"

mkdir -p dist
for arch in x64 arm64; do
  if [ "$arch" = x64 ]; then exe="$x64"; else exe="$arm64"; fi
  zip="dist/DegenView-${tag}-windows-${arch}.zip"
  rm -f "$zip"
  # The updater unpacks `degenview.exe` from the zip's root. The built-in fonts are under the SIL
  # OFL, which wants its text to come with them.
  7z a "$zip" "$exe" \
    ./assets/fonts/OFL-JetBrainsMono.txt ./assets/fonts/OFL-NotoSansSymbols2.txt ./assets/fonts/OFL-Inter.txt ./assets/fonts/OFL-NotoSansSC.txt ./assets/fonts/OFL-NotoSansDevanagari.txt ./assets/fonts/README.md
  # `$q` is a quote and `$f` the file, both filled in by Inno Setup.
  DEGENVIEW_SIGNTOOL="\$q${ssign}\$q \$f" ./tools/windows-installer.sh "$tag" "$exe" "$arch"
done

pwsh -NoProfile -File tools/verify-authenticode.ps1 "$x64" "$arm64" \
  "dist/DegenView-${tag}-windows-x64-setup.exe" "dist/DegenView-${tag}-windows-arm64-setup.exe"
