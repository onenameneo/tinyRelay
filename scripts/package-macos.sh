#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $(uname -s) != Darwin || $(uname -m) != arm64 ]]; then
  printf 'Packaging requires macOS on Apple Silicon.\n' >&2
  exit 1
fi

version=$(node -p 'require("./apps/desktop/package.json").version')
if [[ ! $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]]; then
  printf 'Expected a desktop version in MAJOR.MINOR.PATCH format, got %s.\n' "$version" >&2
  exit 1
fi
if [[ ${GITHUB_REF_TYPE:-} == tag && ${GITHUB_REF_NAME:-} != "v$version" ]]; then
  printf 'Git tag %s does not match desktop version v%s.\n' "${GITHUB_REF_NAME:-<unset>}" "$version" >&2
  exit 1
fi

cargo_version=$(cargo metadata --locked --no-deps --format-version 1 | node -p \
  'JSON.parse(require("node:fs").readFileSync(0, "utf8")).packages.find(p => p.name === "relay-desktop").version')
if [[ $cargo_version != "$version" ]]; then
  printf 'Cargo version %s does not match desktop version %s.\n' "$cargo_version" "$version" >&2
  exit 1
fi

CARGO_TARGET_DIR="$PWD/target" pnpm tauri:build -- --locked
app="$PWD/target/release/bundle/macos/TinyRelay.app"
plist="$app/Contents/Info.plist"
actual_version=$(plutil -extract CFBundleShortVersionString raw -o - "$plist")
if [[ $actual_version != "$version" ]]; then
  printf 'App bundle version %s does not match desktop version %s.\n' "$actual_version" "$version" >&2
  exit 1
fi
executable=$(plutil -extract CFBundleExecutable raw -o - "$plist")
lipo -verify_arch arm64 "$app/Contents/MacOS/$executable"
codesign --verify --deep --strict "$app"

mkdir -p target/release-assets
cd target/release-assets
archive="TinyRelay-v${version}-macos-arm64.zip"
ditto -c -k --sequesterRsrc --keepParent "$app" "$archive"
shasum -a 256 "$archive" > "$archive.sha256"
printf 'Created target/release-assets/%s and its SHA-256 file.\n' "$archive"
