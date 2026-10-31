"""Check that every concrete path in the reference-library indexes exists in the local clones.

Usage: python scripts/check_reference_index.py [clones_dir]
Exit 0 when every path resolves (or the clones are absent), 1 when an index points at a missing
path. Braced alternatives (`a/{b,c}.md`) are expanded; globs and `...` paths are skipped.
"""
import itertools
import os
import pathlib
import re
import sys

repo = pathlib.Path(__file__).resolve().parent.parent
index_dir = repo / ".claude" / "skills" / "reference-library" / "index"
clones = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else os.environ.get("PW_REFERENCES_DIR") or repo / "references")
manifest_ids = {r["id"] for r in __import__("json").loads((repo / "references" / "manifest.json").read_text(encoding="utf-8"))["repos"]}

heading = re.compile(r"^#{2,3} (\S+)")
code = re.compile(r"`([^`]+)`")


def expand(p: str):
    m = re.search(r"\{([^{}]*)\}", p)
    if not m:
        yield p
        return
    for alt in m.group(1).split(","):
        yield from expand(p[: m.start()] + alt + p[m.end():])


missing, checked = [], 0
for md in sorted(index_dir.glob("*.md")):
    repo_id = None
    for line in md.read_text(encoding="utf-8").splitlines():
        h = heading.match(line)
        if h:
            repo_id = h.group(1) if h.group(1) in manifest_ids else None
            continue
        if not repo_id or not (clones / repo_id).exists():
            continue
        for raw in code.findall(line):
            if "/" not in raw or " " in raw or "*" in raw or "..." in raw or raw.startswith(("http", "-", "$")) or "=" in raw or "::" in raw:
                continue
            for p in expand(raw.rstrip("/")):
                candidates = [clones / repo_id / p]
                if p.startswith(repo_id + "/"):
                    candidates.append(clones / p)
                checked += 1
                if not any(c.exists() for c in candidates):
                    missing.append(f"{md.name}: {repo_id}: {p}")

print(f"checked {checked} paths")
for m in missing:
    print("MISSING", m)
sys.exit(1 if missing else 0)
