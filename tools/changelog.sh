#!/usr/bin/env bash
# Prints the changes between a tag and the one before it: tools/changelog.sh v1.2.0
set -euo pipefail

tag="$1"
url="https://github.com/BorisBrock/RawPower"

# A stable version lists everything since the last stable one, not since its last rc.
filter=(--match 'v[0-9]*')
if [[ "$tag" != *-* ]]; then
  filter+=(--exclude '*-*')
fi
previous="$(git describe --tags --abbrev=0 "${filter[@]}" "$tag^" 2>/dev/null || true)"

echo "## Changes"
echo
git log --no-merges --pretty='- %s (%h)' "${previous:+$previous..}$tag"
echo
echo "**Windows warns about the app?** Choose \"More info\", and then \"Run anyway\"." \
  "[All steps](https://borisbrock.github.io/RawPower/start/install/#windows-warns-about-the-app)"
if [[ -n "$previous" ]]; then
  echo
  echo "**All details:** $url/compare/$previous...$tag"
fi
