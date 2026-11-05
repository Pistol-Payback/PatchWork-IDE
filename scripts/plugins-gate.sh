#!/usr/bin/env bash
# The default plugins' gate. Each plugin is a repository of its own beside this one (ADR 0027): its
# check.sh runs this with the plugin's id; with no id this gates every root of the Work Space's
# Plugins group, then runs the built libraries together. Native code is allowed in a store only
# this gate uses, never the user's own decisions.
# Usage: scripts/plugins-gate.sh [id]
set -euo pipefail
cd "$(dirname "$0")/.."
patchwork="$PWD"
plugin="${1:-}"
# The Work Space definition is the app's, in its data folder (ADR 0027); this is where the test copy keeps it.
export PW_WORKSPACE="${PW_WORKSPACE:-$(cd ./../.. && pwd)/PatchWork-Test/New/data/workspaces/PatchWork/patchwork.workspace.json}"

case "${CARGO_TARGET_DIR:-}" in /*) target="$CARGO_TARGET_DIR" ;; "") target="$patchwork/target" ;; *) target="$patchwork/$CARGO_TARGET_DIR" ;; esac
export CARGO_TARGET_DIR="$target" PW_PLUGINS_TARGET="$target" PW_DATA_DIR="$target/plugin-gate-data"
rm -rf "$PW_DATA_DIR"

step() { echo "==> $1"; }
cli() { cargo run -q --locked -p patchwork-cli -- "$@"; }

# One line per selected root: id, path, then its build steps' commands as `id<TAB>path<TAB>run`.
roots="$(PLUGIN="$plugin" python3 -I -c '
import json, os, shlex
want = os.environ["PLUGIN"]
for g in json.load(open(os.environ["PW_WORKSPACE"]))["groups"]:
    if g["name"] != "Plugins": continue
    for r in g["roots"]:
        if want in ("", r["id"]):
            print("\t".join([r["id"], r["path"], " && ".join(shlex.join(s["run"]) for s in r["build"].get("steps", []))]))
')"
[ -n "$roots" ] || { echo "no root \"$plugin\" in the Plugins group"; exit 1; }

while IFS=$'\t' read -r id path run; do
  dir="$path"
  [ -f "$dir/plugin.json" ] || { echo "the plugin root isn't here: $dir"; exit 1; }
  if [ -f "$dir/Cargo.toml" ]; then
    step "$id: cargo fmt";    cargo fmt --all --manifest-path "$dir/Cargo.toml" -- --check
    step "$id: cargo clippy"; cargo clippy --all-targets --all-features --locked --manifest-path "$dir/Cargo.toml" -- -D warnings
    step "$id: cargo test";   cargo test --locked --manifest-path "$dir/Cargo.toml"
  fi
  if [ -f "$dir/law/lakefile.toml" ]; then
    step "$id: Law (Lean)"; (cd "$dir/law" && lake build)
  fi
  if [ -n "$run" ]; then
    step "$id: build (release, into bin/)"; (cd "$dir" && sh -c "$run")
    step "$id: allow this build (gate store)"; cli plugins allow "$id" > /dev/null
  fi
done <<< "$roots"

# Loads with no report but about native code that isn't built or allowed here; what was built loads.
step "patchwork: the plugins load"
{ cli plugins || true; } | ROOTS="$roots" python3 -I -c '
import json, os, sys
native = {"renderer.plugin-known", "plugin.native-missing", "plugin.native-unconfirmed"}
data = json.load(sys.stdin)["data"]
bad = [v["rule"] + ": " + v["message"] for v in data["violations"] if v["rule"] not in native]
plugins = {p["id"]: p for p in data["plugins"]}
for line in os.environ["ROOTS"].splitlines():
    id, _, run = line.split("\t")
    if id not in plugins:
        bad.append("not loaded: " + id)
    elif run:
        bad += [id + ": native " + n["state"] for n in plugins[id].get("native") or [] if n["state"] != "loaded"]
print("\n".join(bad))
sys.exit(1 if bad else 0)
'
# The plugins' architecture is part of the one Work Space ACF (ADR 0018 amendment 2): their Systems
# claim their files with root-qualified selectors.
step "patchwork: the Work Space architecture"
cli check architecture/workspace.acf > /dev/null
if [ -n "$plugin" ]; then echo "All checks passed."; exit 0; fi

step "patchwork: a branch plan through the Rust pack"
cli call island:branch_plan --arg systems=sys.core > /dev/null
step "patchwork: architecture scene through the libraries"
cli scene architecture/workspace.acf --focus sys.patchwork > /dev/null
step "patchwork: Work Space scene through the libraries"
# The Work Space writes its view as a plain ACF (core.* blocks); the ACF tools read only ACF files.
cli workspace --view > /dev/null
view="$(dirname "$PW_WORKSPACE")/.patchwork/workspace.view.acf"
cli scene "$view" > /dev/null
step "patchwork: example scene through the libraries"
cli scene examples/aws-shop.acf --focus sys.shop --plugins examples/plugins > /dev/null
step "patchwork: an architecture function"
cli call patchwork-architecture:systems --arg file=architecture/workspace.acf > /dev/null
# The acf plugin's registered functions, as an agent reaches them (read-only on PatchWork's files).
step "patchwork: acf functions"
cli call acf:info --arg file=architecture/workspace.acf > /dev/null
cli call acf:get --arg file=architecture/workspace.acf --arg key=sys.workspace > /dev/null
cli call acf:walk --arg "file=$view" --arg depth=2 > /dev/null

echo "All checks passed."
