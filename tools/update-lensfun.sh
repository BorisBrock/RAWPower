#!/usr/bin/env bash
# Renews the lens database that is part of the app: tools/update-lensfun.sh [commit]
#
# Writes all XML files of lensfun, unchanged, to assets/lensfun.gz, with a zero byte after each.
# Without a commit, it takes the newest one. Run `cargo test lensfun` afterwards.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."

temporary="$(mktemp -d)"
trap 'rm -rf "$temporary"' EXIT
git -C "$temporary" init --quiet
git -C "$temporary" fetch --quiet --depth 1 https://github.com/lensfun/lensfun.git "${1:-HEAD}"
git -C "$temporary" checkout --quiet FETCH_HEAD -- data
commit="$(git -C "$temporary" rev-parse FETCH_HEAD)"

for file in "$temporary"/data/db/*.xml; do
  cat "$file"
  printf '\0'
done | gzip -9n > "$temporary/lensfun.gz"
mv "$temporary/lensfun.gz" assets/lensfun.gz

{
  echo "The file assets/lensfun.gz, which is also inside the app, contains the lens database of"
  echo "lensfun, by its contributors. The XML files are unchanged, only joined and compressed."
  echo
  echo "Source: https://github.com/lensfun/lensfun/tree/$commit/data/db"
  echo "License: https://creativecommons.org/licenses/by-sa/3.0/, with this text:"
  echo
  cat "$temporary/data/COPYING.CC_BY-SA_3.0"
} > licenses/lensfun-database-CC-BY-SA-3.0.txt
echo "Lens database updated to $commit"
