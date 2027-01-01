#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the cores of the codec drivers from their official sources into
# third_party/lib, as static libraries. Needed once, before the first build.
# For Windows, with MinGW: tools/build-codecs.sh x86_64-w64-mingw32
set -euo pipefail
cd "$(dirname "$0")/.."
host=${1:-}
archives=$PWD/third_party/archive
root=$PWD/third_party${host:+/$host}
export MACOSX_DEPLOYMENT_TARGET=${MACOSX_DEPLOYMENT_TARGET:-13.0}
export CFLAGS="-O3"
cross=${host:+--host=$host}
# MinGW has the stack protector in a library of its own.
[ -z "$host" ] || opus_options=--disable-stack-protector
xiph=https://ftp.osuosl.org/pub/xiph/releases

# name | address | SHA-256 | options for configure
sources="
lame-4.1|https://downloads.sourceforge.net/project/lame/lame/4.1/lame-4.1.tar.gz|9e429838b6f7d222c1c8b13aba22adf51a3dbb5e85ef835a1a9dc3d17967bb11|--disable-frontend --disable-decoder
mpg123-1.34.1|https://www.mpg123.de/download/mpg123-1.34.1.tar.bz2|e96ff1978a60511fa2e23c06bcd056d81f57e2a11de7d3dcbbaca71975fcb0ad|--disable-components --enable-libmpg123
opus-1.6.1|$xiph/opus/opus-1.6.1.tar.gz|6ffcb593207be92584df15b32466ed64bbec99109f007c82205f0194572411a1|--disable-doc --disable-extra-programs ${opus_options:-}
libogg-1.3.6|$xiph/ogg/libogg-1.3.6.tar.gz|83e6704730683d004d20e21b8f7f55dcb3383cdf84c0daedf30bde175f774638|
libvorbis-1.3.7|$xiph/vorbis/libvorbis-1.3.7.tar.xz|b33cc4934322bcbf6efcbacf49e3ca01aadbea4114ec9589d1b1e9d20f72954b|--with-ogg=$root --disable-examples --disable-docs
"

build() {
    local name=$1 address=$2 sum=$3 options=$4
    local archive=$archives/${address##*/} log=$root/$name.log
    [ ! -f "$root/$name.done" ] || { echo "$name: is there"; return; }
    [ -f "$archive" ] || curl -fsSL --retry 2 -o "$archive" "$address"
    echo "$sum  $archive" | shasum -a 256 -c - >/dev/null || { echo "$name: wrong checksum"; return 1; }
    tar -xf "$archive" -C "$root/src"
    # An option for PowerPC that the linker of today refuses.
    perl -pi -e "s/-force_cpusubtype_ALL//g" "$root/src/$name/configure"
    # shellcheck disable=SC2086
    (cd "$root/src/$name" && ./configure --prefix="$root" --disable-shared --enable-static \
        --disable-dependency-tracking $cross $options && make -j4 && make install) >"$log" 2>&1 \
        || { echo "$name: failed, see $log"; return 1; }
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
