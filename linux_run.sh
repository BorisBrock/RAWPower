#!/usr/bin/env bash
# Builds the app if something has changed, and starts it: linux_run.sh [photo or folder]
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

"$root/linux_build.sh"
exec "$root/.build/linux/release/raw-power" "$@"
