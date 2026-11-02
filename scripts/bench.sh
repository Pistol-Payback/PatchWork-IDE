#!/usr/bin/env bash
# ACF benchmark (S4a): release timings of validation, encoding, views, mounts and a one-field
# edit on synthetic documents of the budget fixtures' sizes (A 217, B 5k, C 200k blocks).
# One JSON line per fixture. Usage: scripts/bench.sh [--quick]   (--quick stops at B)
set -euo pipefail
cd "$(dirname "$0")/.."
cargo run --release --locked -q -p pw-store --example acf_bench -- "$@"
