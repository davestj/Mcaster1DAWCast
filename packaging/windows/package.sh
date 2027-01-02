#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the Windows programs on a Mac, signs them with the certificate on a YubiKey (PIV slot 9A), and
# makes the signed installer:
#   packaging/windows/package.sh
# packaging/windows/package.sh --unsigned only makes one for trying out, in target/package/.
# The installer goes to dist/. The PIN is asked for once and is never written down.
# To try it without the YubiKey: TEST_KEY=FILE.p12 TEST_CA=FILE.pem, with the password in TEST_PASS; nothing goes to dist/.
# Needs: brew install mingw-w64 osslsigncode yubico-piv-tool makensis libp11 opensc ykman
set -euo pipefail
# What the shell of whoever builds adds for other projects must not get into the installers.
unset CFLAGS CPPFLAGS CXXFLAGS LDFLAGS CPATH LIBRARY_PATH C_INCLUDE_PATH PKG_CONFIG_PATH RUSTFLAGS
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
name=Mcaster1DAWCast
title="Mcaster1DAWCast"
for tool in osslsigncode makensis x86_64-w64-mingw32-objdump; do command -v $tool >/dev/null || { echo "$tool is missing" >&2; exit 1; }; done

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$root"
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[[ -n "$version" ]]
tools/build-codecs.sh x86_64-w64-mingw32 > /dev/null
target=x86_64-pc-windows-gnu
export CARGO_TARGET_DIR="$PWD/target/package/windows"
cargo build --release --locked -p mcaster1dawcast -p mc1-plugins --target $target
mkdir -p "$work/app/licenses"
# Our effects for other programs.
x86_64-w64-mingw32-strip -o "$work/plugin.dll" "$CARGO_TARGET_DIR/$target/release/mc1_plugins.dll"
CARGO_TARGET_DIR="$root/target" cargo run -q --locked -p mc1-plugins --bin mc1-bundle -- "$work/plugin.dll" "$work/plugins" x86_64-win > /dev/null
plugin="plugins/Mcaster1 MC1 Effects.vst3/Contents/x86_64-win/Mcaster1 MC1 Effects.vst3"
x86_64-w64-mingw32-strip -o "$work/app/$name.exe" "$CARGO_TARGET_DIR/$target/release/mcaster1dawcast.exe"
x86_64-w64-mingw32-strip -o "$work/app/fdk-aac.dll" third_party/x86_64-w64-mingw32/bin/libfdk-aac-2.dll
cp LICENSE "$work/app/LICENSE.txt"
cp licenses/*.txt LICENSE-EXCEPTION.md THIRD-PARTY.md "$work/app/licenses/"
packaging/licenses.py "$work/app/licenses/Libraries.txt" $target
cp packaging/windows/installer.nsi assets/icon/icon.ico "$work/"
cd "$work"
# Only what every Windows has.
if x86_64-w64-mingw32-objdump -p app/*.exe app/*.dll plugin.dll | grep 'DLL Name' | grep -iE 'libgcc|libstdc|winpthread'; then
    echo "A library is missing in the installer" >&2; exit 1
fi

if [[ "${1:-}" == --unsigned ]]; then
    # For trying the installer out. The name says what it is, and it stays out of dist/.
    out="$name-$version-Windows-x64-Setup-unsigned.exe"
    makensis -V2 -WX "-DVERSION=$version" "-DNUMBER=${version%%-*}" -DAPP=app "-DOUT=$out" installer.nsi
    cp "$out" "$root/target/package/"
    ls -l "$root/target/package/$out"
    exit
fi

if [[ -n "${TEST_KEY:-}" ]]; then
    pin="${TEST_PASS:-}"; roots="$TEST_CA"
    with=(-pkcs12 "$TEST_KEY")
else
    roots=/etc/ssl/cert.pem
    module="$(brew --prefix)/lib/libykcs11.dylib"
    export OPENSSL_MODULES="$(brew --prefix)/lib/ossl-modules" # where osslsigncode finds libp11
    ykman piv info | grep -q 'PIN tries remaining: *3/3' || { echo "The YubiKey isn't there, or not all 3 PIN tries are left. Enter the right PIN elsewhere first." >&2; exit 1; }
    # The certificate goes in as a file: under the same id the key also has Yubico's own, which osslsigncode would prefer.
    ykman piv certificates export 9a own.pem 2> /dev/null
    openssl verify -CAfile "$roots" -untrusted "$here/ssl.com-codesigning-ecc-r2.pem" -purpose any own.pem
    with=(-pkcs11module "$module" -certs own.pem -key "pkcs11:id=%01;type=private"
        -ac "$here/ssl.com-codesigning-ecc-r2.pem")
    if [[ -t 0 ]]; then
        read -rsp "PIN of the YubiKey: " pin; echo
    else
        pin="$(osascript -e "text returned of (display dialog \"PIN of the YubiKey, to sign $title $version for Windows. If the key blinks after this, touch it.\" default answer \"\" with hidden answer with title \"$title\")")"
    fi
fi
[[ -n "$pin" ]] || { echo "No PIN, nothing signed" >&2; exit 1; }
if [[ -z "${TEST_KEY:-}" ]]; then
    PIN="$pin" pkcs11-tool --module "$module" --login --pin env:PIN --list-objects --type privkey > login.txt 2>&1 \
        || { echo "That PIN is wrong; one try is used up. Nothing signed." >&2; exit 1; }
fi

# The PIN goes through standard input: osslsigncode does not reliably read it any other way.
sign() {
    printf %s "$pin" | osslsigncode sign "${with[@]}" -readpass - -h sha256 -n "$title" -i https://mcaster1.com/mcaster1dawcast/ \
        -ts http://ts.ssl.com -in "$1" -out "$1.signed"
    osslsigncode verify -CAfile "$roots" -TSA-CAfile /etc/ssl/cert.pem -in "$1.signed" > verified.txt 2>&1 \
        || { cat verified.txt >&2; echo "The signature of $1 is not valid" >&2; exit 1; }
    grep -E 'Subject:.*(David|Test)|Timestamp time|Succeeded' verified.txt | sort -u
    mv "$1.signed" "$1"
}

# makensis runs this for the uninstaller. The PIN isn't in the file, only passed on to it.
{ echo 'set -euo pipefail'; declare -p with title roots; declare -f sign; echo 'sign "$1"'; } > uninstaller.sh

out="$name-$version-Windows-x64-Setup.exe"
sign "app/$name.exe"
for f in app/*.dll "$plugin"; do sign "$f"; done
pin="$pin" makensis -V2 -WX "-DSIGN=bash uninstaller.sh" "-DVERSION=$version" "-DNUMBER=${version%%-*}" -DAPP=app "-DOUT=$out" installer.nsi
sign "$out"
shasum -a 256 "$out" > "$out.sha256"
to="$root/dist"; [[ -z "${TEST_KEY:-}" ]] || to="${TEST_OUT:?where the trial goes}"
mkdir -p "$to"
cp "$out" "$out.sha256" "$to/"
cat "$out.sha256"
