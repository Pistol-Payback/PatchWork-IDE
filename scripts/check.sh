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
step "patchwork check"; cargo run -q --locked -p patchwork-cli -- check
step "patchwork plugins"; cargo run -q --locked -p patchwork-cli -- plugins --plugins plugins --plugins examples/plugins > /dev/null
step "example documents"; cargo run -q --locked -p patchwork-cli -- validate examples/aws-shop.acf --plugins plugins --plugins examples/plugins
step "architecture scene"; cargo run -q --locked -p patchwork-cli -- scene architecture/patchwork.acf --focus sys.patchwork > /dev/null
step "render scene"; cargo run -q --locked -p patchwork-cli -- scene examples/aws-shop.acf --focus sys.shop --plugins plugins --plugins examples/plugins > /dev/null
step "isolation plan"; cargo run -q --locked -p patchwork-cli -- session plan --select sys.workspace,sys.index > /dev/null
step "work space"; cargo run -q --locked -p patchwork-cli -- workspace > /dev/null
step "render profiles"; cargo run -q --locked -p patchwork-cli -- render-profiles examples/aws-shop.acf --plugins plugins --plugins examples/plugins
step "shared editor snapshot"; node vendor/shared-text-editor/scripts/verify-snapshot.mjs
step "reference index"; python3 -I scripts/check_reference_index.py
step "lean (lake build)"; (cd proofs && "$LAKE" build)
step "bend kernels"
for f in analysis/bend/*.bend; do bend run-rs "$f"; done

echo "All checks passed."
