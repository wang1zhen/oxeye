#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
export RUSTUP_TOOLCHAIN=1.98.1
export MACOSX_DEPLOYMENT_TARGET=12.0
version=1.0.0
stage="$(mktemp -d)"
keychain="$stage/signing.keychain-db"
cleanup() {
  if [[ -f "$keychain" ]]; then security delete-keychain "$keychain" || true; fi
  rm -rf "$stage"
}
trap cleanup EXIT
mkdir -p "$root/dist"

rustup target add --toolchain "$RUSTUP_TOOLCHAIN" aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --locked --target aarch64-apple-darwin
cargo build --release --locked --target x86_64-apple-darwin

app="$stage/dmg/Oxeye.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$stage/oxeye.iconset"
lipo -create target/aarch64-apple-darwin/release/oxeye \
  target/x86_64-apple-darwin/release/oxeye -output "$app/Contents/MacOS/oxeye"
lipo "$app/Contents/MacOS/oxeye" -verify_arch arm64 x86_64
for arch in arm64 x86_64; do
  # GPUI supports macOS 12 and later; both slices must say so.
  vtool -arch "$arch" -show-build "$app/Contents/MacOS/oxeye" \
    | grep -Eq '^[[:space:]]*(minos|version)[[:space:]]+12\.0'
done
cp packaging/macos/Info.plist "$app/Contents/Info.plist"
cp LICENSE "$app/Contents/Resources/LICENSE"
cp THIRD_PARTY_NOTICES.md "$app/Contents/Resources/THIRD_PARTY_NOTICES.md"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" assets/icons/oxeye-1024.png \
    --out "$stage/oxeye.iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" assets/icons/oxeye-1024.png \
    --out "$stage/oxeye.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$stage/oxeye.iconset" -o "$app/Contents/Resources/oxeye.icns"
plutil -lint "$app/Contents/Info.plist"

# With a Developer ID the app is signed and notarized. MACOS_CERTIFICATE and
# MACOS_NOTARY_KEY are the .p12 and .p8 files in base64. Without them the app is
# only signed ad hoc, still under the same hardened runtime.
identity=-
timestamp=--timestamp=none
if [[ -n "${MACOS_CERTIFICATE:-}" ]]; then
  : "${MACOS_CERTIFICATE_PASSWORD:?}" "${MACOS_NOTARY_KEY:?}" \
    "${MACOS_NOTARY_KEY_ID:?}" "${MACOS_NOTARY_ISSUER:?}"
  password="$(openssl rand -hex 24)"
  printf %s "$MACOS_CERTIFICATE" | base64 --decode > "$stage/certificate.p12"
  printf %s "$MACOS_NOTARY_KEY" | base64 --decode > "$stage/notary.p8"
  security create-keychain -p "$password" "$keychain"
  security set-keychain-settings -lut 21600 "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  security import "$stage/certificate.p12" -k "$keychain" \
    -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
  # codesign only builds the chain from keychains on the search list. Deleting
  # the keychain at the end takes it off again.
  security list-keychains -d user -s "$keychain" \
    $(security list-keychains -d user | tr -d '"')
  identity="$(security find-identity -v -p codesigning "$keychain" \
    | awk '/Developer ID Application/ { print $2; exit }')"
  test -n "$identity"
  timestamp=--timestamp
fi
codesign --force --options runtime "$timestamp" --sign "$identity" "$app"
codesign --verify --deep --strict --verbose=2 "$app"
ln -s /Applications "$stage/dmg/Applications"
image="$root/dist/oxeye-$version-macos-universal.dmg"
hdiutil create -volname Oxeye -srcfolder "$stage/dmg" -ov -format UDZO "$image"
hdiutil verify "$image"
if [[ "$identity" != - ]]; then
  codesign --force --timestamp --sign "$identity" "$image"
  xcrun notarytool submit "$image" --wait --timeout 30m --key "$stage/notary.p8" \
    --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER"
  # Fails unless notarization was accepted.
  xcrun stapler staple "$image"
  spctl --assess --type open --context context:primary-signature --verbose=2 "$image"
fi
