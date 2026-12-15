#!/bin/sh
# Builds dist/AetherTerm.app for this Mac.
#
#   --release   for Apple and Intel Macs, and packs it as a disk image
#
# The result is signed for no particular developer. macOS asks people who
# download it for confirmation; avoiding that needs a Developer ID signature
# and notarization.
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
target=${CARGO_TARGET_DIR:-target}
app=dist/AetherTerm.app
host=$(rustc -vV | sed -n 's/^host: //p')
targets=$host
[ "${1:-}" = --release ] && targets="aarch64-apple-darwin x86_64-apple-darwin"

export MACOSX_DEPLOYMENT_TARGET=11.0
# Slower to build than the default, but the program is a tenth smaller.
export CARGO_PROFILE_RELEASE_LTO=fat
# File names in the program should not tell who built it and where.
cargo_home=${CARGO_HOME:-$HOME/.cargo}
export RUSTFLAGS="--remap-path-prefix=$HOME=home --remap-path-prefix=$cargo_home/registry/src=crates --remap-path-prefix=$PWD=aetherterm"
export CFLAGS="-ffile-prefix-map=$HOME=home -ffile-prefix-map=$cargo_home/registry/src=crates"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
programs=
for t in $targets; do
  cargo build --release --locked -p aetherterm --target "$t"
  programs="$programs $target/$t/release/aetherterm"
done
# shellcheck disable=SC2086 # several files, none with spaces of their own
lipo -create $programs -output "$app/Contents/MacOS/aetherterm"
if strings -a "$app/Contents/MacOS/aetherterm" | grep -q "$HOME"; then
  echo "The program contains the path of your home directory" >&2
  exit 1
fi

# The bundled font's licence must travel with it.
cp crates/aether-render/fonts/OFL.txt "$app/Contents/Resources/JetBrainsMono-OFL.txt"
cp assets/AetherTerm.icns "$app/Contents/Resources/AetherTerm.icns"
# Shown when a program in the terminal asks for something private. macOS counts
# that as the terminal's request and refuses it without these texts.
usage=$(for key in AppleEvents Microphone Camera Contacts CalendarsFullAccess \
  RemindersFullAccess PhotoLibrary LocationWhenInUse SpeechRecognition \
  BluetoothAlways LocalNetwork SystemAdministration; do
  echo "  <key>NS${key}UsageDescription</key>"
  echo "  <string>A program running in AetherTerm asks for this.</string>"
done)
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>AetherTerm</string>
  <key>CFBundleIdentifier</key><string>dev.aetherterm.AetherTerm</string>
  <key>CFBundleExecutable</key><string>aetherterm</string>
  <key>CFBundleIconFile</key><string>AetherTerm</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Folder</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.folder</string></array>
    </dict>
  </array>
$usage
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict>
</plist>
PLIST
codesign --force --options runtime --entitlements scripts/entitlements.plist --sign - "$app"
echo "Built $app"

if [ "${1:-}" = --release ]; then
  image=dist/AetherTerm-$version.dmg
  stage=$(mktemp -d)
  ditto "$app" "$stage/AetherTerm.app"
  ln -s /Applications "$stage/Applications"
  hdiutil create -quiet -ov -volname AetherTerm -fs HFS+ -format UDZO -srcfolder "$stage" "$image"
  rm -rf "$stage"
  (cd dist && shasum -a 256 "AetherTerm-$version.dmg" > "AetherTerm-$version.dmg.sha256")
  echo "Built $image"
fi
