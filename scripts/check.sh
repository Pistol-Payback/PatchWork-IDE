#!/usr/bin/env bash
# PatchWork gate: fmt, clippy, tests, architecture check, Lean proofs, Bend kernels.
set -euo pipefail
cd "$(dirname "$0")/.."

LAKE="${HOME}/.elan/bin/lake"
[ -x "$LAKE" ] || [ -x "$LAKE.exe" ] || LAKE=lake

step() { echo "==> $1"; }

step "cargo fmt";       cargo fmt --all -- --check
step "cargo clippy";    cargo clippy --all-targets --locked -- -D warnings
step "cargo test";      cargo test --locked
# The default plugins are plugins like any other (ADR 0017): they live in ../PatchWork-Plugins,
# which has its own gate (its check.sh builds and tests them against this checkout). This gate
# needs only their data, to check PatchWork's own ACF. The gate's store is empty: no plugin code
# runs in this gate, and the user's own decisions are never read.
case "${CARGO_TARGET_DIR:-}" in /*) target="$CARGO_TARGET_DIR" ;; "") target="$PWD/target" ;; *) target="$PWD/$CARGO_TARGET_DIR" ;; esac
export PW_DATA_DIR="$target/gate-data"
rm -rf "$PW_DATA_DIR"
step "patchwork check"; cargo run -q --locked -p patchwork-cli -- check --require-pack
# Every ACF round-trips through the binary encoding exactly (ADR 0019, until the cutover).
step "binary ACF round trip"; cargo run -q --locked -p patchwork-cli -- acf convert --check architecture/patchwork.acf architecture/workspace.acf examples/aws-shop.acf --plugins examples/plugins > /dev/null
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
step "shared editor snapshot"; node vendor/shared-text-editor/scripts/verify-snapshot.mjs
step "reference index"; python3 -I scripts/check_reference_index.py
step "lean (lake build)"; (cd proofs && "$LAKE" build)
step "bend kernels"
for f in analysis/bend/*.bend; do bend run-rs "$f"; done

echo "All checks passed."
