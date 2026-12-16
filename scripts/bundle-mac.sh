#!/usr/bin/env bash
# Build Cue as a signed macOS app bundle: target/release/bundle/Cue.app
#
#   scripts/bundle-mac.sh            build and sign the app
#   scripts/bundle-mac.sh --install  also copy it to /Applications and open it
#
# Signing: ad-hoc by default. Set CUE_SIGN_IDENTITY to the name of a code-signing
# certificate in your keychain (see README) so macOS keeps Cue's Accessibility
# permission across rebuilds.
set -euo pipefail

BUNDLE_ID="io.github.huxleymc.cue"
APP_NAME="Cue"
EXE="cue"

install=false
for arg in "$@"; do
  case "$arg" in
    --install) install=true ;;
    -h|--help) sed -n '2,10p' "$0"; exit 0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This builds a macOS app, so run it on a Mac." >&2
  exit 1
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

version="$(sed -n 's/^version *= *"\(.*\)"/\1/p' Cargo.toml | head -1)"
version="${version:-0.1.0}"
build="$(git rev-list --count HEAD 2>/dev/null || echo 1)"

echo "Building $APP_NAME $version ($build)…"
cargo build --release -p cue

target_dir="$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
target_dir="${target_dir:-$root/target}"
app="$target_dir/release/bundle/$APP_NAME.app"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$target_dir/release/$EXE" "$app/Contents/MacOS/$EXE"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>$BUNDLE_ID</string>
  <key>CFBundleName</key>
  <string>$APP_NAME</string>
  <key>CFBundleDisplayName</key>
  <string>$APP_NAME</string>
  <key>CFBundleExecutable</key>
  <string>$EXE</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>$version</string>
  <key>CFBundleVersion</key>
  <string>$build</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>LSMinimumSystemVersion</key>
  <string>11.0</string>
  <key>LSUIElement</key>
  <true/>
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSHumanReadableCopyright</key>
  <string>Cue</string>
</dict>
</plist>
PLIST
printf 'APPL????' > "$app/Contents/PkgInfo"

identity="${CUE_SIGN_IDENTITY:--}"
if [[ "$identity" == "-" ]]; then
  echo "Signing ad-hoc (set CUE_SIGN_IDENTITY to keep permissions across rebuilds)…"
else
  echo "Signing with \"$identity\"…"
fi
codesign --force --sign "$identity" --identifier "$BUNDLE_ID" "$app"
codesign --verify --strict "$app"
echo "Built $app"

if $install; then
  dest="/Applications/$APP_NAME.app"
  # Quit a running copy so the new one starts fresh.
  pkill -f "$dest/Contents/MacOS/$EXE" 2>/dev/null || true
  sleep 0.5
  rm -rf "$dest"
  ditto "$app" "$dest"
  echo "Installed $dest"
  open "$dest"
fi
