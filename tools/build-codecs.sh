#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the cores of the codec drivers from their official sources into
# third_party/lib, as static libraries. Needed once, before the first build.
# For other systems, on a Mac:
#   tools/build-codecs.sh x86_64-w64-mingw32     Windows, with MinGW
#   tools/build-codecs.sh x86_64-apple-darwin    Macs with an Intel processor
#   tools/build-codecs.sh x86_64-linux-gnu       Linux, with zig
set -euo pipefail
cd "$(dirname "$0")/.."
host=${1:-}
archives=$PWD/third_party/archive
root=$PWD/third_party${host:+/$host}
export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-13.0}
export CFLAGS="-O3"
# What the shell adds for other projects must not get in.
unset CPPFLAGS CXXFLAGS LDFLAGS CPATH LIBRARY_PATH C_INCLUDE_PATH PKG_CONFIG_PATH
cross=${host:+--host=$host}
# MinGW has the stack protector in a library of its own.
case $host in *mingw32) opus_options=--disable-stack-protector ;; esac
xiph=https://ftp.osuosl.org/pub/xiph/releases

# name | address | SHA-256 | options for configure
sources="
lame-4.1|https://downloads.sourceforge.net/project/lame/lame/4.1/lame-4.1.tar.gz|9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11|--disable-frontend --disable-decoder
mpg123-1.34.1|https://www.mpg123.de/download/mpg123-1.34.1.tar.bz2|e96ff1978a60511fa2e23c06bcd056d81f57e2a11de7d3dcbbaca71975fcb0ad|--disable-components --enable-libmpg123
opus-1.6.1|$xiph/opus/opus-1.6.1.tar.gz|6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1|--disable-doc --disable-extra-programs ${opus_options:-}
libogg-1.3.6|$xiph/ogg/libogg-1.3.6.tar.gz|83e6704730683d004d20e21b8f7f55dcb3383cdf84c0daedf30bde175f774638|
libvorbis-1.3.7|$xiph/vorbis/libvorbis-1.3.7.tar.xz|b33cc4934322bcbf6efcbacf49e3ca01aadbea4114ec9589d1b1e9d20f72954b|--with-ogg=$root --disable-examples --disable-docs
"
# AAC on Windows and Linux. A library of its own next to the program: see
# LICENSE-EXCEPTION.md. That of Debian and Ubuntu has no AAC+.
case $host in
    *mingw32) fdk_options="--enable-shared --disable-static LDFLAGS=-static-libgcc CXXFLAGS=-O2" ;;
    # libtool does not get along with zig, so that is linked below.
    *linux-gnu) fdk_options="--with-pic CXXFLAGS=-O2" ;;
esac
[ -z "${fdk_options:-}" ] || sources+="fdk-aac-2.0.3|https://downloads.sourceforge.net/project/opencore-amr/fdk-aac/fdk-aac-2.0.3.tar.gz|829b6b89eef382409cda6857fd82af84fabb63417b08ede9ea7a553f811cb79e|$fdk_options
"

compiler() {
    case $host in
        *mingw32) export CROSS=$host- ;;
        *apple-darwin) export CC="clang -arch ${host%%-*}" CXX="clang++ -arch ${host%%-*}" ;;
        *linux-gnu)
            local target="${host%%-*}-linux-gnu.2.35 -fno-sanitize=undefined -Wno-date-time"
            # Two builds at the same time would wait for each other forever.
            export ZIG_GLOBAL_CACHE_DIR=$root/zig-cache ZIG_LOCAL_CACHE_DIR=$root/zig-cache
            export CC="python-zig cc -target $target" CXX="python-zig c++ -target $target" \
                AR="python-zig ar" RANLIB="python-zig ranlib" LD="python-zig cc -target $target" ;;
    esac
}

build() {
    local name=$1 address=$2 sum=$3 options=$4
    local archive=$archives/${address##*/} log=$root/$name.log common
    common="--disable-dependency-tracking $cross"
    [ ! -f "$root/$name.done" ] || { echo "$name: is there"; return; }
    [ -f "$archive" ] || curl -fsSL --retry 2 -o "$archive" "$address"
    echo "$sum  $archive" | shasum -a 256 -c - >/dev/null || { echo "$name: wrong checksum"; return 1; }
    tar -xf "$archive" -C "$root/src"
    # An option for PowerPC that the linker of today refuses.
    sed -i.tmp 's/-force_cpusubtype_ALL//g' "$root/src/$name/configure"
    # shellcheck disable=SC2086
    (cd "$root/src/$name" && compiler &&  ./configure --prefix="$root" --disable-shared --enable-static \
        $common $options && make -j4 && make install) >"$log" 2>&1 \
        || { echo "$name: failed, see $log"; return 1; }
    if [[ $name$host == fdk-aac*linux-gnu ]]; then
        # shellcheck disable=SC2086
        (compiler && $CXX -shared -s -Wl,-soname,libfdk-aac.so.2 -o "$root/lib/libfdk-aac.so.2" \
            -Wl,--whole-archive "$root/lib/libfdk-aac.a" -Wl,--no-whole-archive) >>"$log" 2>&1 \
            || { echo "$name: failed, see $log"; return 1; }
    fi
    touch "$root/$name.done"
    echo "$name: done"
}

mkdir -p "$archives" "$root/src"
pids=()
while IFS='|' read -r name address sum options; do
    [ -n "$name" ] || continue
    # libvorbis needs libogg first; the others do not depend on each other.
    case $name in
        libogg*) build "$name" "$address" "$sum" "$options" ;;
        *) build "$name" "$address" "$sum" "$options" & pids+=($!) ;;
    esac
done <<<"$sources"
for pid in "${pids[@]}"; do wait "$pid"; done
ls -l "$root"/lib/*.a
