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
# The default plugins live in ../PatchWork-Plugins (ADR 0016/0017): build their native libraries
# from source and test them; then allow exactly those builds in a store the gate alone uses —
# the user's own decisions are never read or written here.
plugins="$(cd .. && pwd)/PatchWork-Plugins"
case "${CARGO_TARGET_DIR:-}" in /*) target="$CARGO_TARGET_DIR" ;; "") target="$PWD/target" ;; *) target="$PWD/$CARGO_TARGET_DIR" ;; esac
# Its own build folder: it has its own lockfile, so sharing PatchWork's would mix artifacts.
export PW_PLUGINS_TARGET="$target/plugins"
step "plugins: build"; sh "$plugins/build.sh"
step "plugins: test";  CARGO_TARGET_DIR="$PW_PLUGINS_TARGET" cargo test --locked --manifest-path "$plugins/Cargo.toml"
export PW_DATA_DIR="$target/gate-data"
rm -rf "$PW_DATA_DIR"
step "plugins: allow these builds (gate store)"
cargo run -q --locked -p patchwork-cli -- plugins allow core > /dev/null
cargo run -q --locked -p patchwork-cli -- plugins allow patchwork-architecture > /dev/null
step "patchwork check"; cargo run -q --locked -p patchwork-cli -- check
step "patchwork plugins"; cargo run -q --locked -p patchwork-cli -- plugins --plugins examples/plugins > /dev/null
step "example documents"; cargo run -q --locked -p patchwork-cli -- validate examples/aws-shop.acf --plugins examples/plugins
step "architecture scene"; cargo run -q --locked -p patchwork-cli -- scene architecture/patchwork.acf --focus sys.patchwork > /dev/null
step "render scene"; cargo run -q --locked -p patchwork-cli -- scene examples/aws-shop.acf --focus sys.shop --plugins examples/plugins > /dev/null
step "isolation plan"; cargo run -q --locked -p patchwork-cli -- session plan --select sys.workspace,sys.index > /dev/null
step "work space"; cargo run -q --locked -p patchwork-cli -- workspace > /dev/null
step "render profiles"; cargo run -q --locked -p patchwork-cli -- render-profiles examples/aws-shop.acf --plugins examples/plugins
step "shared editor snapshot"; node vendor/shared-text-editor/scripts/verify-snapshot.mjs
step "reference index"; python3 -I scripts/check_reference_index.py
step "lean (lake build)"; (cd proofs && "$LAKE" build)
step "bend kernels"
for f in analysis/bend/*.bend; do bend run-rs "$f"; done

echo "All checks passed."
