#!/usr/bin/env bash
# Updates a clone of an AUR repository to a release, and commits it there. Does not push.
#   packaging/aur/update.sh <rawpower or rawpower-bin> <version> <folder of the clone>
#
# Takes the PKGBUILD from here, sets the version and the checksums, and builds the package
# to test it. Its dependencies must be installed.
set -euo pipefail

if [[ $# -ne 3 || ! "$2" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "Usage: $0 <package> <version, such as 1.2.0> <folder of the clone>" >&2
  exit 1
fi
package="$1"
version="$2"
clone="$(realpath "$3")"
template="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/$package/PKGBUILD"

# If two releases overlap, the older one may finish last.
current="$(sed -n 's/^\s*pkgver = //p' "$clone/.SRCINFO" 2>/dev/null || true)"
if [[ -n "$current" ]] && (($(vercmp "$current" "$version") > 0)); then
  echo "$package is already at $current, which is newer than $version"
  exit 0
fi

# Keeps downloads and builds out of the clone.
work="$(mktemp -d -p "${TMPDIR:-/var/tmp}")"
trap 'rm -rf "$work"' EXIT
export SRCDEST="$work" BUILDDIR="$work" PKGDEST="$work"

cd "$clone"
sed "s/^pkgver=.*/pkgver=$version/; /^sha256sums=/d" "$template" > PKGBUILD
sums="$(makepkg --geninteg)"
# Where it was in the template.
sed "s/^pkgver=.*/pkgver=$version/" "$template" |
  awk -v sums="$sums" '/^sha256sums=/ { print sums; next } { print }' > PKGBUILD
makepkg --force --noconfirm
makepkg --printsrcinfo > .SRCINFO

git add PKGBUILD .SRCINFO
if git diff --cached --quiet; then
  echo "$package is already at $version"
else
  git commit -q -m "Update to $version"
fi
