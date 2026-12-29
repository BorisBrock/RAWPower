#!/usr/bin/env bash
# Sets the version of the app in Cargo.toml and Cargo.lock: tools/set-version.sh 1.2.0
#
# The release workflow and the AUR package run this with the version of the tag.
# The repository itself stays at 0.0.0, so do not commit the result.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

version="${1:-}"
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?$ ]]; then
  echo "Usage: $0 <version>, such as 1.2.0 or 1.2.0-rc1" >&2
  exit 1
fi

for file in Cargo.toml Cargo.lock; do
  # The line after the name. It may end with \r on Windows.
  sed -i -E "/^name = \"raw-power\"\r?$/{n;s/\"[^\"]*\"/\"$version\"/}" "$file"
  grep -qF "version = \"$version\"" "$file"
done
echo "Version set to $version"
