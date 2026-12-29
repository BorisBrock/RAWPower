#!/usr/bin/env bash
# Packs the app into .build/linux/packages/, after linux_build.sh has built it:
#   RawPower-<version>-linux-x64.tar.gz     portable folder
#   RawPower-<version>-linux-x64.AppImage   one file that runs on its own
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

version="$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
name="RawPower-$version-linux-x64"
build=.build/linux
out="$build/packages"
app="$out/$name"
rm -rf "$out"
mkdir -p "$app"

# The app looks for libraries in its own folder first.
install -m755 "$build/release/raw-power" "$app/"
install -m644 "$build/release/libwebgpu_dawn.so" "$app/"
strip "$app/raw-power"
strip --strip-unneeded "$app/libwebgpu_dawn.so"
# Not every distribution has the same version of OpenSSL.
ldd "$app/raw-power" | awk '/lib(ssl|crypto)\.so/ { print $3 }' | while read -r library; do
  install -m644 "$library" "$app/"
done
install -m644 assets/raw-power.desktop LICENSE README.md "$app/"
install -m644 assets/icon-512.png "$app/raw-power.png"
cp -R licenses "$app/"
tar -czf "$app.tar.gz" --owner=0 --group=0 -C "$out" "$name"

# Fetches a tool, unless it is there already, and checks that it is the expected one.
fetch() {
  local file="$build/tools/$1" url="$2" sum="$3"
  mkdir -p "$build/tools"
  [[ -f "$file" ]] || curl -fsSL --retry 3 -o "$file" "$url"
  echo "$sum  $file" | sha256sum --check --quiet
  chmod +x "$file"
}
github=https://github.com/AppImage
fetch appimagetool "$github/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage" \
  ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
fetch runtime "$github/type2-runtime/releases/download/20251108/runtime-x86_64" \
  2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

# The same folder, with the names that an AppImage needs.
ln -s raw-power "$app/AppRun"
ln -s raw-power.png "$app/.DirIcon"
# Without FUSE, which build servers do not have, the tool unpacks itself.
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$build/tools/appimagetool" --no-appstream \
  --runtime-file "$build/tools/runtime" "$app" "$app.AppImage"
rm -r "$app"

ls -lh "$out"
