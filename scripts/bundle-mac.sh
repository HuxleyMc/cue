#!/usr/bin/env bash
# Build Cue as a signed macOS app bundle: target/release/bundle/Cue.app
#
#   scripts/bundle-mac.sh            build and sign the app
#   scripts/bundle-mac.sh --install  also copy it to /Applications and open it
#   scripts/bundle-mac.sh --universal  one app for Apple Silicon and Intel Macs
#   CUE_BINARY=path/to/cue scripts/bundle-mac.sh  wrap a binary built elsewhere (releases use this)
#
# Signing: macOS ties Cue's Accessibility permission to how the app is signed.
# An ad-hoc signature changes on every build, so the permission would be lost
# each time. To avoid that, the script signs with a self-signed certificate
# called "Cue Local Signing" in your login keychain, and makes it the first
# time if it isn't there. It never leaves your Mac and isn't trusted for
# anything else.
#   CUE_SIGN_IDENTITY="Other cert"  sign with a certificate you already have
#   CUE_SIGN_IDENTITY=-             sign ad-hoc (permission resets each build)
set -euo pipefail

BUNDLE_ID="io.github.huxleymc.cue"
APP_NAME="Cue"
EXE="cue"

install=false
universal=false
for arg in "$@"; do
  case "$arg" in
    --install) install=true ;;
    --universal) universal=true ;;
    -h|--help) sed -n '2,18p' "$0"; exit 0 ;;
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

if [[ -n "${CUE_BINARY:-}" ]]; then
  target_dir="$root/target"
else
  target_dir="$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
  target_dir="${target_dir:-$root/target}"
fi
app="$target_dir/release/bundle/$APP_NAME.app"

if [[ -n "${CUE_BINARY:-}" ]]; then
  echo "Bundling $APP_NAME $version ($build) from $CUE_BINARY…"
  binary="$CUE_BINARY"
elif $universal; then
  echo "Building $APP_NAME $version ($build) for Apple Silicon and Intel…"
  cargo build --release --locked -p cue --target aarch64-apple-darwin
  cargo build --release --locked -p cue --target x86_64-apple-darwin
  binary="$target_dir/release/$EXE-universal"
  mkdir -p "$target_dir/release"
  lipo -create -output "$binary" \
    "$target_dir/aarch64-apple-darwin/release/$EXE" \
    "$target_dir/x86_64-apple-darwin/release/$EXE"
else
  echo "Building $APP_NAME $version ($build)…"
  cargo build --release -p cue
  binary="$target_dir/release/$EXE"
fi

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/$EXE"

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

LOCAL_CERT="Cue Local Signing"

# Print the SHA-1 of a code-signing identity whose name matches $1, if any.
# Not -v: a self-signed certificate isn't "trusted", but codesign can still use it.
find_identity() {
  { security find-identity -p codesigning 2>/dev/null || true; } \
    | awk -v name="\"$1\"" 'index($0, name) && !found { print $2; found = 1 }'
}

# Make a self-signed code-signing certificate in the login keychain.
make_local_cert() {
  local tmp pass keychain
  tmp="$(mktemp -d)"
  pass="$(/usr/bin/openssl rand -hex 16)"
  keychain="$HOME/Library/Keychains/login.keychain-db"
  [[ -f "$keychain" ]] || keychain="$HOME/Library/Keychains/login.keychain"
  cat > "$tmp/cert.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $LOCAL_CERT
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF
  if /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 3650 \
       -config "$tmp/cert.cnf" -keyout "$tmp/key.pem" -out "$tmp/cert.pem" >/dev/null 2>&1 \
    && /usr/bin/openssl pkcs12 -export -inkey "$tmp/key.pem" -in "$tmp/cert.pem" \
       -name "$LOCAL_CERT" -passout "pass:$pass" -out "$tmp/cert.p12" >/dev/null 2>&1 \
    && security import "$tmp/cert.p12" -k "$keychain" -P "$pass" -T /usr/bin/codesign >/dev/null 2>&1
  then
    rm -rf "$tmp"
    return 0
  fi
  rm -rf "$tmp"
  return 1
}

identity="${CUE_SIGN_IDENTITY:-}"
sign_with=""
if [[ "$identity" == "-" ]]; then
  echo "Signing ad-hoc. macOS will ask for Accessibility again after each build."
  sign_with="-"
elif [[ -n "$identity" ]]; then
  echo "Signing with \"$identity\"…"
  sign_with="$identity"
else
  sign_with="$(find_identity "$LOCAL_CERT")"
  if [[ -z "$sign_with" ]]; then
    echo "Making a local signing certificate, \"$LOCAL_CERT\", in your login keychain."
    echo "It lets macOS remember Cue's Accessibility permission between builds."
    if make_local_cert; then
      sign_with="$(find_identity "$LOCAL_CERT")"
    fi
  fi
  if [[ -n "$sign_with" ]]; then
    echo "Signing with \"$LOCAL_CERT\". If macOS asks whether codesign may use it, choose Always Allow."
  else
    echo "Couldn't make or find \"$LOCAL_CERT\", so signing ad-hoc instead."
    echo "Cue still works, but macOS will ask for Accessibility again after each build."
    sign_with="-"
  fi
fi

if ! codesign --force --sign "$sign_with" --identifier "$BUNDLE_ID" "$app" \
   || ! codesign --verify --strict "$app"; then
  if [[ "$sign_with" == "-" ]]; then
    echo "codesign failed." >&2
    exit 1
  fi
  echo "Signing with that certificate failed, so signing ad-hoc instead."
  sign_with="-"
  codesign --force --sign - --identifier "$BUNDLE_ID" "$app"
  codesign --verify --strict "$app"
fi
echo "Built $app"

if $install; then
  dest="/Applications/$APP_NAME.app"
  # Who signed the installed copy and the new one: an Authority line, or adhoc.
  signer() {
    { codesign -dvv "$1" 2>&1 || true; } \
      | sed -n 's/^Authority=//p; s/^Signature=adhoc$/adhoc/p' | awk 'NR == 1'
  }
  old_signer=""
  [[ -d "$dest" ]] && old_signer="$(signer "$dest")"
  new_signer="$(signer "$app")"
  # Quit a running copy so the new one starts fresh.
  pkill -f "$dest/Contents/MacOS/$EXE" 2>/dev/null || true
  sleep 0.5
  rm -rf "$dest"
  ditto "$app" "$dest"
  echo "Installed $dest"
  # A permission granted to a differently signed Cue shows as on but doesn't
  # work. Clear Cue's own entry so macOS asks once more for the new signature.
  if [[ -n "$old_signer" && ( "$old_signer" != "$new_signer" || "$new_signer" == "adhoc" ) ]]; then
    echo "Cue's signature changed, so clearing its old Accessibility entry. Cue will ask once more."
    tccutil reset Accessibility "$BUNDLE_ID" >/dev/null 2>&1 || true
  fi
  open "$dest"
fi
