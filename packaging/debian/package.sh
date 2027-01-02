#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Makes the package for Debian 12, Ubuntu 22.04 and newer (64-bit Intel and AMD), on a Mac:
#   packaging/debian/package.sh
# The program is built here. mc1desktop only packs them, in a temporary folder, and signs them with Mcaster1's
# GnuPG keys, which never leave that server. Nothing is installed there.
# To dist/: the package with a signature inside, as debsigs makes it, FILE.deb.asc beside it, and the checksum.
set -euo pipefail
# What the shell of whoever builds adds for other projects must not get into the installers.
unset CFLAGS CPPFLAGS CXXFLAGS LDFLAGS CPATH LIBRARY_PATH C_INCLUDE_PATH PKG_CONFIG_PATH RUSTFLAGS
cd "$(dirname "$0")/../.."
name=mcaster1dawcast
target=x86_64-unknown-linux-gnu
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[[ -n "$version" ]]
tools="$PWD/third_party/tools/python/bin"
if [[ ! -x "$tools/python-zig" || ! -x "$tools/cargo-zigbuild" ]]; then
    python3 -m venv "$PWD/third_party/tools/python"
    "$tools/pip" install -q ziglang==0.17.1 cargo-zigbuild
fi
export PATH="$tools:$PATH"
tools/build-codecs.sh x86_64-linux-gnu > /dev/null

# ALSA from Debian 12, only to build against. The program uses the one of the system.
alsa="$PWD/third_party/x86_64-linux-gnu/alsa"
if [[ ! -f "$alsa/alsa.pc" ]]; then
    mkdir -p "$alsa"
    for part in libasound2:44c77b076a7b11ae99712439022d822245b1994c435da564ebd320bb676faf4c \
        libasound2-dev:6eddd5b43c03cdd769f6b6f4506abcbc84c19d4bada2b3036d1fd921a9875d7a; do
        deb="$alsa/${part%%:*}.deb"
        curl -fsSL --retry 3 -o "$deb" "https://deb.debian.org/debian/pool/main/a/alsa-lib/${part%%:*}_1.2.8-1+b1_amd64.deb"
        echo "${part##*:}  $deb" | shasum -a 256 -c - > /dev/null
        dpkg-deb -x "$deb" "$alsa"
    done
    sed "s|^prefix=.*|prefix=$alsa/usr|" "$alsa/usr/lib/x86_64-linux-gnu/pkgconfig/alsa.pc" > "$alsa/alsa.pc"
fi

# The C library is that of Ubuntu 22.04.
export ZIG_GLOBAL_CACHE_DIR="$PWD/third_party/x86_64-linux-gnu/zig-cache"
PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_LIBDIR="$alsa" CARGO_TARGET_DIR="$PWD/target/package/linux" \
    cargo zigbuild --release --locked -p mcaster1dawcast -p mc1-plugins --target $target.2.35
built="target/package/linux/$target/release/mcaster1dawcast"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
root="$work/root"; own="$root/usr/lib/$name"; doc="$root/usr/share/doc/$name"
mkdir -p "$own" "$doc/licenses" "$root"/{DEBIAN,usr/bin,usr/share/{applications,icons/hicolor}}
install -m755 "$built" "$own/$name"
# Our effects for other programs.
cargo run -q --locked -p mc1-plugins --bin mc1-bundle -- "target/package/linux/$target/release/libmc1_plugins.so" "$root/usr/lib/vst3" x86_64-linux > /dev/null
# That of Debian and Ubuntu has no AAC+.
install -m644 third_party/x86_64-linux-gnu/lib/libfdk-aac.so.2 "$own/"
ln -s "../lib/$name/$name" "$root/usr/bin/$name"
install -m644 packaging/debian/$name.desktop "$root/usr/share/applications/"
for s in 16 32 48 64 128 256 512; do
    install -Dm644 assets/icon/icon-$s.png "$root/usr/share/icons/hicolor/${s}x$s/apps/$name.png"
done
for f in licenses/*.txt LICENSE-EXCEPTION.md THIRD-PARTY.md; do install -m644 "$f" "$doc/licenses/"; done
packaging/licenses.py "$doc/licenses/Libraries.txt" $target
cat > "$doc/copyright" <<E
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Mcaster1DAWCast
Source: https://mcaster1.com/mcaster1dawcast/
Comment: The licenses of the libraries inside the program and beside it are in licenses/.

Files: *
Copyright: 2027 David St. John
License: GPL-3.0-or-later
 On Debian systems the full text is in /usr/share/common-licenses/GPL-3.
E
# With "-beta", Debian would take the finished version for an older one.
cat > "$root/DEBIAN/control" <<E
Package: $name
Version: $(tr - '~' <<<"$version")
Architecture: amd64
Maintainer: Mcaster1 <support@mcaster1.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= 2.35), libasound2 | libasound2t64, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libvulkan1, mesa-vulkan-drivers | vulkan-icd
Recommends: xdg-desktop-portal
Section: sound
Priority: optional
Homepage: https://mcaster1.com/mcaster1dawcast/
Description: digital audio workstation
 Records and edits on many tracks: cut, move and fade clips, mix them, put VST3
 effects on the master, and export as WAV, AIFF, FLAC, MP3, M4A, Ogg Opus, Ogg
 Vorbis and AAC, at a loudness you choose.
 .
 This is an early test version for Linux.
E
chmod -R u=rwX,go=rX "$root"

there() {
    set -euo pipefail
    umask 077
    program_key=2FF8B80FF66E5921E334EBF1FBBA271A411228C8 # Binary Code Signing 2026
    package_key=2938A446D0963EB7EB27CAB6A1E1FFEDC7E79F5B # Debian Package Signing 2026
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    cd "$work"
    mkdir files
    tar xp -C files
    sign() { gpg --batch --yes --local-user "$1" --digest-algo SHA256 --detach-sign "${@:4}" --output "$3" "$2"; }
    # Whether FILE ($3) was signed by exactly this key.
    good() { gpg --batch --status-fd 1 --verify "$2" "$3" 2> /dev/null | grep -q "^\[GNUPG:\] VALIDSIG $1 " && echo "$3: signed by $1" >&2; }
    for p in mcaster1dawcast; do
        program=files/usr/lib/mcaster1dawcast/$p
        if ldd "$program" | grep 'not found' >&2; then echo "$p needs more than this system has" >&2; exit 1; fi
        "$program" --version >&2
        sign $program_key "$program" "files/usr/share/doc/mcaster1dawcast/$p.asc" --armor
        good $program_key "files/usr/share/doc/mcaster1dawcast/$p.asc" "$program"
        chmod 644 "files/usr/share/doc/mcaster1dawcast/$p.asc"
    done
    chmod 755 files
    dpkg-deb --build --root-owner-group -Zxz files out.deb > /dev/null
    # debsigs signs the three parts of a package joined together.
    ar x out.deb
    cat debian-binary control.tar.xz data.tar.xz > whole
    sign $package_key whole _gpgorigin
    good $package_key _gpgorigin whole
    # Added by hand: "ar q" would also rewrite the names that dpkg-deb gave the other parts.
    size=$(stat -c %s _gpgorigin)
    { printf '%-16s%-12s%-6s%-6s%-8s%-10s`\n' _gpgorigin "$(date +%s)" 0 0 100644 "$size"; cat _gpgorigin; } >> out.deb
    if ((size % 2)); then echo >> out.deb; fi
    [[ "$(ar t out.deb | tr '\n' ' ')" == "debian-binary control.tar.xz data.tar.xz _gpgorigin " ]]
    sign $package_key out.deb out.deb.asc --armor
    good $package_key out.deb.asc out.deb
    dpkg-deb --info out.deb >&2
    tar c out.deb out.deb.asc
}
mkdir "$work/back" && mkdir -p dist
COPYFILE_DISABLE=1 tar c --no-xattrs -C "$root" . |
    ssh -o BatchMode=yes mc1desktop "bash -c $(printf %q "$(declare -f there); there")" | tar x -C "$work/back"
deb="Mcaster1DAWCast-$version-Debian-amd64.deb"
cp "$work/back/out.deb" "dist/$deb"
cp "$work/back/out.deb.asc" "dist/$deb.asc"
chmod 644 "dist/$deb" "dist/$deb.asc"
cd dist && shasum -a 256 "$deb" | tee "$deb.sha256"
