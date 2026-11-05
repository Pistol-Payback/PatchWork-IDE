#!/usr/bin/env bash
# PatchWork gate: fmt, clippy, tests, architecture check, Lean proofs, Bend kernels.
set -euo pipefail
cd "$(dirname "$0")/.."
# The Work Space definition is the app's, in its data folder (ADR 0027); this is where the test copy keeps it.
export PW_WORKSPACE="${PW_WORKSPACE:-$(cd ./../.. && pwd)/PatchWork-Test/New/data/workspaces/PatchWork/patchwork.workspace.json}"

LAKE="${HOME}/.elan/bin/lake"
[ -x "$LAKE" ] || [ -x "$LAKE.exe" ] || LAKE=lake

step() { echo "==> $1"; }

step "cargo fmt";       cargo fmt --all -- --check
step "cargo clippy";    cargo clippy --all-targets --locked -- -D warnings
step "cargo test";      cargo test --locked
# The default plugins are plugins like any other (ADR 0017): each is a repository of its own beside
# this one (ADR 0027), with its own gate (scripts/plugins-gate.sh runs them all). The one plugin
# program that runs in this gate is the Rust pack, built from its root by the Work Space's recipe
# and allowed in the gate's own store. A root the gate can't reach fails it (ADR 0025), and the
# user's own decisions are never read.
case "${CARGO_TARGET_DIR:-}" in /*) target="$CARGO_TARGET_DIR" ;; "") target="$PWD/target" ;; *) target="$PWD/$CARGO_TARGET_DIR" ;; esac
export PW_DATA_DIR="$target/gate-data"
rm -rf "$PW_DATA_DIR"
step "build the Rust pack from its root"
pack="$(python3 -I -c '
import json, os, shlex
root = next(r for g in json.load(open(os.environ["PW_WORKSPACE"]))["groups"] for r in g.get("roots", []) if r["id"] == "patchwork-rust")
print(root["path"])
for s in root["build"]["steps"]: print(shlex.join(s["run"]))
')"
dir="$(echo "$pack" | head -n 1)"
[ -f "$dir/plugin.json" ] || { echo "the patchwork-rust root isn't here: $dir"; exit 1; }
echo "$pack" | tail -n +2 | while read -r run; do (cd "$dir" && PW_PLUGINS_TARGET="$target" sh -c "$run"); done
cargo run -q --locked -p patchwork-cli -- plugins allow patchwork-rust > /dev/null
step "patchwork check"; cargo run -q --locked -p patchwork-cli -- check --require-pack
# Every ACF round-trips through the binary encoding exactly (ADR 0019, until the cutover).
step "binary ACF round trip"; cargo run -q --locked -p patchwork-cli -- acf convert --check architecture/workspace.acf examples/aws-shop.acf --plugins examples/plugins > /dev/null
# Every plugin loads; the only reports allowed are about native code, which never runs here.
step "patchwork plugins"
{ cargo run -q --locked -p patchwork-cli -- plugins --plugins examples/plugins || true; } | python3 -I -c '
import json, sys
native = {"renderer.plugin-known", "plugin.native-missing", "plugin.native-unconfirmed"}
other = [v for v in json.load(sys.stdin)["data"]["violations"] if v["rule"] not in native]
for v in other: print(v["rule"] + ": " + v["message"])
sys.exit(1 if other else 0)
'
step "example documents"; cargo run -q --locked -p patchwork-cli -- validate examples/aws-shop.acf --plugins examples/plugins
step "isolation plan"; cargo run -q --locked -p patchwork-cli -- session plan --select sys.workspace,sys.index > /dev/null
step "work space"; cargo run -q --locked -p patchwork-cli -- workspace > /dev/null
step "render profiles"; cargo run -q --locked -p patchwork-cli -- render-profiles examples/aws-shop.acf --plugins examples/plugins
# The fact catalogue (ADR 0021): a release build reopens the Work Space's facts within the budget
# (rule 1: performance is a feature), from the same generation (nothing re-cut). Best of three.
step "fact catalogue: warm open within budget (release)"
cargo build -q --release --locked -p patchwork-cli
exe="$target/release/patchwork"
"$exe" call patchwork:facts | python3 -I -c '
import json, subprocess, sys, time
exe, budget = sys.argv[1], 1500
def generation(env):
    # A successful envelope from a published generation, else None (two failures never match).
    g = env.get("data", {}).get("result", {}).get("generation") if env.get("status") == "ok" else None
    return g if isinstance(g, int) and g > 0 else None
first = generation(json.load(sys.stdin))
best, same = None, first is not None
for _ in range(3):
    t = time.monotonic()
    out = subprocess.run([exe, "call", "patchwork:facts"], capture_output=True, text=True).stdout
    ms = (time.monotonic() - t) * 1000
    best = ms if best is None else min(best, ms)
    same &= generation(json.loads(out)) == first
print(f"warm open: {best:.0f} ms (budget {budget} ms), generation {first}")
sys.exit(0 if same and best <= budget else 1)
' "$exe"
step "shared editor snapshot"; node vendor/shared-text-editor/scripts/verify-snapshot.mjs
step "reference index"; python3 -I scripts/check_reference_index.py
step "lean (lake build)"; (cd proofs && "$LAKE" build)
step "bend kernels"
for f in analysis/bend/*.bend; do bend run-rs "$f"; done

echo "All checks passed."
