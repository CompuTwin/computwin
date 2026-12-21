#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

cd "$ROOT"

cargo build --release -p fabric-cli

target/release/computwin validate examples/designs/minimal-leaf-spine/design.v
cargo test -p fabric-viewer --lib
