#!/usr/bin/env python3
"""Convert MetaEditor UTF-16 logs fetched from the VM into metaeditor.json and UTF-8 logs."""

import json
import re
import sys
from pathlib import Path


ERROR_RE = re.compile(
    r"^(?P<file>.*?)\((?P<line>\d+),(?P<column>\d+)\)\s*:\s*"
    r"(?P<severity>error|warning|fatal error|remark)\s+"
    r"(?P<code>\d+):\s*(?P<message>.*)$"
)


def read_log(path: Path) -> str:
    raw = path.read_bytes()
    if raw.startswith(b"\xff\xfe") or raw.startswith(b"\xfe\xff"):
        return raw.decode("utf-16")
    if raw.startswith(b"\xef\xbb\xbf"):
        return raw.decode("utf-8-sig")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError:
        return raw.decode("utf-16", errors="replace")


def parse_log(path: Path):
    text = read_log(path)
    errors = []
    warnings = []
    result_errors = None
    result_warnings = None
    for line in text.splitlines():
        line = line.strip()
        match = ERROR_RE.match(line)
        if match:
            item = {
                "line": int(match.group("line")),
                "column": int(match.group("column")),
                "severity": match.group("severity"),
                "code": int(match.group("code")),
                "message": match.group("message").strip(),
            }
            if item["severity"] == "warning":
                warnings.append(item)
            else:
                errors.append(item)
            continue
        result_match = re.search(
            r"result:?\s+(\d+)\s+errors?,\s+(\d+)\s+warnings?", line, re.IGNORECASE
        )
        if result_match:
            result_errors = int(result_match.group(1))
            result_warnings = int(result_match.group(2))
    if result_errors is None:
        raise SystemExit(f"no Result line in {path}")
    return {
        "text": text,
        "errors": errors,
        "warnings": warnings,
        "error_count": max(result_errors, len(errors)),
        "warning_count": max(result_warnings or 0, len(warnings)),
    }


def main(argv):
    if len(argv) != 4:
        raise SystemExit("usage: metaeditor-conformance.py <raw-dir> <out-json> <out-logs-dir>")
    raw_dir = Path(argv[1])
    out_json = Path(argv[2])
    out_logs = Path(argv[3])
    out_logs.mkdir(parents=True, exist_ok=True)

    run = json.loads(read_log(raw_dir / "run.json").lstrip("\ufeff"))
    metaeditor = str(run.get("metaeditor", "unknown")).strip()
    entries = []
    for item in sorted(run.get("files", []), key=lambda value: value["path"]):
        rel_path = item["path"]
        log_name = rel_path.replace("/", "_")
        log_stem = log_name[:-4] if log_name.endswith(".mq5") else log_name
        raw_log = raw_dir / f"{log_stem}.log"
        if not raw_log.exists():
            raw_log = raw_dir / Path(item["log"]).name
        parsed = parse_log(raw_log)
        out_log = out_logs / f"{log_stem}.log"
        out_log.write_text(parsed["text"].replace("\r\n", "\n"), encoding="utf-8")
        entries.append(
            {
                "path": rel_path,
                "accept": parsed["error_count"] == 0,
                "errors": parsed["error_count"],
                "warnings": parsed["warning_count"],
                "diagnostics": parsed["errors"] + parsed["warnings"],
            }
        )

    document = {
        "metaeditor": metaeditor,
        "measured": "2026-12-23",
        "command": 'MetaEditor64.exe /compile:"<file>" /log:"<log>"',
        "files": entries,
    }
    out_json.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main(sys.argv)
