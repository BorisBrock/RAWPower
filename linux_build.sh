#!/usr/bin/env bash
# Builds the app into .build/linux/release/. Arguments are passed on to cargo.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"

CARGO_TARGET_DIR="$PWD/.build/linux" cargo build --release --locked "$@"
