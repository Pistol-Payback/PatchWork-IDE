#!/usr/bin/env bash
# Clone or update the reference library in references/manifest.json (see references.ps1).
# Usage: scripts/references.sh [--update]
set -uo pipefail
cd "$(dirname "$0")/.."
update=${1:-}
python3 - "$update" <<'PY'
import json, os, subprocess, sys, pathlib
update = sys.argv[1] == "--update"
# The list is the app's, beside its Work Space definition (ADR 0027).
definition = pathlib.Path(os.environ.get("PW_WORKSPACE") or "../../PatchWork-Test/New/data/workspaces/PatchWork/patchwork.workspace.json").resolve()
library = next(g["referenceManifest"] for g in json.loads(definition.read_text())["groups"] if "referenceManifest" in g)
refs = definition.parent / pathlib.Path(library["path"]).parent
clones = pathlib.Path(os.environ.get("PW_REFERENCES_DIR") or library["clones"])
lock = {}
for r in json.loads((refs / "manifest.json").read_text())["repos"]:
    url = r.get("url")
    if not url:
        continue
    d = refs / r["id"]
    if not (d / ".git").exists():
        print("clone ", r["id"]); subprocess.run(["git", "clone", "--quiet", "--depth", "1", "--single-branch", url, str(d)])
    elif update:
        print("update", r["id"]); subprocess.run(["git", "-C", str(d), "fetch", "--quiet", "--depth", "1", "origin"]); subprocess.run(["git", "-C", str(d), "reset", "--quiet", "--hard", "FETCH_HEAD"])
    if (d / ".git").exists():
        head = subprocess.run(["git", "-C", str(d), "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        date = subprocess.run(["git", "-C", str(d), "log", "-1", "--format=%cs"], capture_output=True, text=True).stdout.strip()
        lock[r["id"]] = {"url": url, "commit": head, "date": date}
    else:
        lock[r["id"]] = {"url": url, "commit": None, "error": "clone failed"}
(refs / "lock.json").write_text(json.dumps(lock, indent=2) + "\n")
print(f"lock: references/lock.json ({len(lock)} repos)")
PY
