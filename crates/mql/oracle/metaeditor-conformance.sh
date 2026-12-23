#!/usr/bin/env bash
# Run MetaEditor /compile over conformance/valid and conformance/invalid on the Windows VM and
# write conformance/metaeditor.json (plus UTF-8 copies of the logs under conformance/logs/).
#
# Requires: ssh/scp key access to the VM, python3, and a project folder C:\dv\mql on the VM.
# Coordinates through C:\dv\VM-LOCK.txt: never run while another session holds a fresh lock.
set -euo pipefail

VM_HOST="${MQL_VM_HOST:-nico@192.168.64.7}"
VM_KEY="${MQL_VM_KEY:-$HOME/.ssh/kali_ed25519}"
VM_DIR="${MQL_VM_DIR:-C:/dv/mql}"
VM_WIN='C:\dv\mql'
VM_LOCK="${MQL_VM_LOCK:-C:\\dv\\VM-LOCK.txt}"
SSH=(ssh -i "$VM_KEY" -o BatchMode=yes -o ConnectTimeout=15 "$VM_HOST")
SCP=(scp -i "$VM_KEY" -o BatchMode=yes -o ConnectTimeout=15)

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [ -n "$( "${SSH[@]}" "if exist ${VM_LOCK} (type ${VM_LOCK})" 2>/dev/null || true )" ]; then
    echo "VM lock ${VM_LOCK} exists; not running:" >&2
    "${SSH[@]}" "type ${VM_LOCK}" >&2 || true
    exit 1
fi

release_lock() {
    "${SSH[@]}" "del /q ${VM_LOCK} 2>nul" >/dev/null 2>&1 || true
}
trap release_lock EXIT

STAMP="$(date -u '+%Y-%m-%dT%H:%M:%SZ')"
"${SSH[@]}" "powershell -NoProfile -Command \"Set-Content -Path '${VM_LOCK}' -Value 'mql-conformance | MetaEditor run | ${STAMP}'\"" >/dev/null

REMOTE_ROOT="${VM_WIN}\\conformance"
"${SSH[@]}" "mkdir \"${REMOTE_ROOT}\\valid\" \"${REMOTE_ROOT}\\invalid\" \"${REMOTE_ROOT}\\semantic_valid\" \"${REMOTE_ROOT}\\semantic_invalid\" \"${REMOTE_ROOT}\\logs\" 2>nul & del /q \"${REMOTE_ROOT}\\valid\\*.mq5\" 2>nul & del /q \"${REMOTE_ROOT}\\invalid\\*.mq5\" 2>nul & del /q \"${REMOTE_ROOT}\\semantic_valid\\*.mq5\" 2>nul & del /q \"${REMOTE_ROOT}\\semantic_invalid\\*.mq5\" 2>nul & del /q \"${REMOTE_ROOT}\\logs\\*.log\" 2>nul & echo ok" >/dev/null

"${SCP[@]}" oracle/metaeditor-conformance.ps1 "${VM_HOST}:${VM_DIR}/metaeditor-conformance.ps1" >/dev/null
for dir in valid invalid semantic_valid semantic_invalid; do
    if [ -d "conformance/$dir" ]; then
        "${SCP[@]}" conformance/"$dir"/*.mq5 "${VM_HOST}:${VM_DIR}/conformance/$dir/" >/dev/null
    fi
done

echo "Compiling conformance corpus on ${VM_HOST}..."
"${SSH[@]}" "powershell -NoProfile -ExecutionPolicy Bypass -File \"${VM_WIN}\\metaeditor-conformance.ps1\" -Root \"${REMOTE_ROOT}\"" 2>&1 | tail -5

rm -rf conformance/logs_raw
mkdir -p conformance/logs_raw
"${SCP[@]}" -r "${VM_HOST}:${VM_DIR}/conformance/run.json" conformance/logs_raw/run.json >/dev/null
"${SCP[@]}" -r "${VM_HOST}:${VM_DIR}/conformance/logs/." conformance/logs_raw/ >/dev/null

python3 oracle/metaeditor-conformance.py conformance/logs_raw conformance/metaeditor.json conformance/logs

echo "Wrote conformance/metaeditor.json"
