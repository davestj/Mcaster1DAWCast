#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the app bundle, a DMG and a PKG in dist/, signed and notarized.
#
#   packaging/macos/package.sh              everything
#   packaging/macos/package.sh --no-notary  sign only, for trying things out
#
# Needs both Developer ID certificates in the keychain, and notarization credentials stored
# with `xcrun notarytool store-credentials PROFILE`. MC1_NOTARY_PROFILE names another profile.
set -euo pipefail
# What the shell of whoever builds adds for other projects must not get into the installers.
unset CFLAGS CPPFLAGS CXXFLAGS LDFLAGS CPATH LIBRARY_PATH C_INCLUDE_PATH PKG_CONFIG_PATH RUSTFLAGS
cd "$(dirname "$0")/../.."

NOTARIZE=1
[[ "${1:-}" == "--no-notary" ]] && NOTARIZE=0
PROFILE="${MC1_NOTARY_PROFILE:-Mcaster1}"
NAME=Mcaster1DAWCast
TITLE=Mcaster1DAWCast
ID=com.mcaster1.mcaster1dawcast
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
NUMBER="${VERSION%%-*}"
OLDEST=13.0
SYSTEMS=(aarch64-apple-darwin x86_64-apple-darwin)
DIST="$PWD/dist"
WORK="$DIST/work"
APP="$WORK/$NAME.app"
OUT="$DIST/$NAME-$VERSION-macOS-universal"

identity() { security find-identity -v | sed -n "s/.*\"\($1: .*\)\"/\1/p" | head -1; }
SIGN_APP="$(identity 'Developer ID Application')"
SIGN_PKG="$(identity 'Developer ID Installer')"
[[ -n "$SIGN_APP" && -n "$SIGN_PKG" ]] || { echo "No Developer ID certificates in the keychain" >&2; exit 1; }
[[ -n "$VERSION" ]]

echo "== Build $VERSION"
export MACOSX_DEPLOYMENT_TARGET=$OLDEST
tools/build-codecs.sh > /dev/null
tools/build-codecs.sh x86_64-apple-darwin > /dev/null
export CARGO_TARGET_DIR="$PWD/target/package/mac"
targets=()
for system in "${SYSTEMS[@]}"; do targets+=(--target "$system"); done
cargo build --release --locked -p mcaster1dawcast -p mc1-plugins -p mc1-plugins-au "${targets[@]}"
both() { lipo -create "$CARGO_TARGET_DIR/${SYSTEMS[0]}/release/$1" "$CARGO_TARGET_DIR/${SYSTEMS[1]}/release/$1" -output "$2"; }
rm -rf "$WORK" "$OUT.dmg" "$OUT.pkg"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/licenses"
both mcaster1dawcast "$APP/Contents/MacOS/$NAME"
strip -x "$APP/Contents/MacOS/$NAME"
cp assets/icon/icon.icns "$APP/Contents/Resources/icon.icns"
cp LICENSE "$APP/Contents/Resources/licenses/$NAME.txt"
cp LICENSE-EXCEPTION.md THIRD-PARTY.md "$APP/Contents/Resources/licenses/"
for f in licenses/*.txt; do [[ "$f" == */fdk-aac.txt ]] || cp "$f" "$APP/Contents/Resources/licenses/"; done
# Our effects for other programs, as VST3 and as Audio Units.
PLUGINS="$WORK/plugins"
mkdir -p "$PLUGINS"
bundle() { CARGO_TARGET_DIR="$PWD/target" cargo run -q --locked -p mc1-plugins --bin mc1-bundle -- "$@" > /dev/null; }
for part in mc1_plugins:MacOS mc1_plugins_au:component; do
    both "lib${part%:*}.dylib" "$WORK/plugin.dylib"
    strip -x "$WORK/plugin.dylib"
    bundle "$WORK/plugin.dylib" "$PLUGINS" "${part#*:}"
done
rm "$WORK/plugin.dylib"
packaging/licenses.py "$APP/Contents/Resources/licenses/Libraries.txt" "${SYSTEMS[@]}"

# Nothing but the system's own libraries, or it would only start on this Mac.
if otool -L "$APP"/Contents/MacOS/* "$PLUGINS"/*/Contents/MacOS/* | grep -E '^\s' | grep -vE '^\s+(/System/|/usr/lib/)'; then
    echo "A library from this Mac is linked in" >&2; exit 1
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleIdentifier</key><string>$ID</string>
	<key>CFBundleName</key><string>$NAME</string>
	<key>CFBundleDisplayName</key><string>$TITLE</string>
	<key>CFBundleExecutable</key><string>$NAME</string>
	<key>CFBundleIconFile</key><string>icon</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleShortVersionString</key><string>$VERSION</string>
	<key>CFBundleVersion</key><string>$NUMBER</string>
	<key>LSMinimumSystemVersion</key><string>$OLDEST</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.music</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSMicrophoneUsageDescription</key><string>$TITLE records from the sound input you choose.</string>
	<key>NSHumanReadableCopyright</key><string>Copyright © 2027 David St. John. GPL-3.0-or-later.</string>
</dict>
</plist>
PLIST
plutil -lint -s "$APP/Contents/Info.plist"

echo "== Sign"
codesign --force --timestamp --options runtime --entitlements packaging/macos/entitlements.plist --sign "$SIGN_APP" "$APP"
codesign --verify --deep --strict "$APP"
for p in "$PLUGINS"/*; do
    codesign --force --timestamp --options runtime --sign "$SIGN_APP" "$p"
    codesign --verify --strict "$p"
done

notarize() {
    [[ $NOTARIZE == 1 ]] || return 0
    local answer id
    answer="$(xcrun notarytool submit "$1" --keychain-profile "$PROFILE" --wait 2>&1)" || true
    echo "$answer" | grep -E '^ *(id|status):|rror' | sort -u
    if ! grep -q 'status: Accepted' <<<"$answer"; then
        id="$(sed -n 's/^ *id: //p' <<<"$answer" | head -1)"
        [[ -z "$id" ]] || xcrun notarytool log "$id" --keychain-profile "$PROFILE" >&2
        return 1
    fi
}

[[ $NOTARIZE == 0 ]] || echo "== Notarize the app"
ditto -c -k --keepParent "$APP" "$WORK/app.zip"
notarize "$WORK/app.zip"
[[ $NOTARIZE == 0 ]] || xcrun stapler staple -q "$APP"

echo "== DMG"
mkdir "$WORK/dmg"
ditto "$APP" "$WORK/dmg/$NAME.app"
ln -s /Applications "$WORK/dmg/Applications"
cp LICENSE "$WORK/dmg/License.txt"
ditto "$PLUGINS" "$WORK/dmg/MC1 effects for other programs"
hdiutil create -quiet -volname "$TITLE $VERSION" -srcfolder "$WORK/dmg" -fs HFS+ -format UDZO "$OUT.dmg"
codesign --force --timestamp --sign "$SIGN_APP" "$OUT.dmg"

echo "== PKG"
mkdir "$WORK/root" "$WORK/pkg"
ditto "$APP" "$WORK/root/$NAME.app"
pkgbuild --quiet --analyze --root "$WORK/root" "$WORK/parts.plist"
# Always into Applications, not over a copy found somewhere else.
plutil -replace 0.BundleIsRelocatable -bool NO "$WORK/parts.plist"
pkgbuild --quiet --root "$WORK/root" --component-plist "$WORK/parts.plist" --install-location /Applications \
    --identifier "$ID.pkg" --version "$NUMBER" "$WORK/pkg/app.pkg"
mkdir -p "$WORK/shared/VST3" "$WORK/shared/Components"
ditto "$PLUGINS"/*.vst3 "$WORK/shared/VST3/Mcaster1 MC1 Effects.vst3"
ditto "$PLUGINS"/*.component "$WORK/shared/Components/Mcaster1 MC1 Effects.component"
pkgbuild --quiet --analyze --root "$WORK/shared" "$WORK/shared.plist"
for n in 0 1; do plutil -replace $n.BundleIsRelocatable -bool NO "$WORK/shared.plist"; done
pkgbuild --quiet --root "$WORK/shared" --component-plist "$WORK/shared.plist" --install-location /Library/Audio/Plug-Ins \
    --identifier "$ID.plugins.pkg" --version "$NUMBER" "$WORK/pkg/plugins.pkg"
cp LICENSE "$WORK/pkg/License.txt"
cat > "$WORK/distribution.xml" <<XML
<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>$TITLE $VERSION</title>
    <license file="License.txt"/>
    <options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>
    <domains enable_localSystem="true"/>
    <volume-check><allowed-os-versions><os-version min="$OLDEST"/></allowed-os-versions></volume-check>
    <choices-outline><line choice="default"/></choices-outline>
    <choice id="default" title="$TITLE"><pkg-ref id="$ID.pkg"/><pkg-ref id="$ID.plugins.pkg"/></choice>
    <pkg-ref id="$ID.pkg" version="$NUMBER">app.pkg</pkg-ref>
    <pkg-ref id="$ID.plugins.pkg" version="$NUMBER">plugins.pkg</pkg-ref>
</installer-gui-script>
XML
productbuild --quiet --distribution "$WORK/distribution.xml" --package-path "$WORK/pkg" --resources "$WORK/pkg" \
    --timestamp --sign "$SIGN_PKG" "$OUT.pkg"

[[ $NOTARIZE == 0 ]] || echo "== Notarize the DMG and PKG"
notarize "$OUT.dmg" & dmg=$!
notarize "$OUT.pkg" & pkg=$!
wait $dmg; wait $pkg
if [[ $NOTARIZE == 1 ]]; then
    xcrun stapler staple -q "$OUT.dmg"
    xcrun stapler staple -q "$OUT.pkg"
fi
# One for each file: the update check on the website only lists files that have theirs.
cd "$DIST"
for f in "$(basename "$OUT")".{dmg,pkg}; do shasum -a 256 "$f" | tee "$f.sha256"; done
