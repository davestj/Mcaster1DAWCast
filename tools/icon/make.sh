#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Draws the app icon and the icons for the tray, and makes the files for every system. Needs a Mac, magick and rsvg-convert.
#   tools/icon/make.sh          draws first, about two minutes
#   tools/icon/make.sh files    only the files again, from the drawings in target/icon
set -euo pipefail
cd "$(dirname "$0")/../.."
to=assets/icon; work=target/icon; mkdir -p "$work"
if [[ "${1:-}" != files ]]; then
    rustc -O --edition 2024 -o "$work/draw" tools/icon/draw.rs
    nice "$work/draw" 1024 180 > "$work/large.pam"            # with the margin Apple wants
    nice "$work/draw" 512 180 1 1000 > "$work/small.pam"      # fewer parts, to the edge
fi
# The playhead shines on what is around it, and the tile throws a shadow.
shine() { # drawing, result, x of the playhead, width, top, height, blur
    magick "$1" \( -size "$(magick identify -format %wx%h "$1")" xc:black -fill '#1fc4f0' -draw "roundrectangle $3,$5 $(($3 + $4)),$(($5 + $6)) $4,$4" -blur "0x$7" \) \
        -channel RGB -compose Screen -composite +channel "$2"
}
shine "$work/large.pam" "$work/large.png" 604 60 200 640 26
shine "$work/small.pam" "$work/small.png" 318 50 80 400 11
magick "$work/large.png" \( +clone -background black -shadow 38x14+0+12 \) +swap \
    -background none -layers merge +repage -gravity center -crop 1024x1024+0-6 +repage -strip "PNG32:$to/icon-1024.png"
# The same picture to the edge, for Windows and Linux.
magick "$work/large.png" -gravity center -crop 836x836+0+0 +repage -resize 512x512 -strip "PNG32:$to/icon-512.png"
for s in 64 128 256; do magick "$to/icon-512.png" -filter Lanczos -resize ${s}x$s -strip "PNG32:$to/icon-$s.png"; done
for s in 16 20 24 32 40 48; do magick "$work/small.png" -filter Lanczos -resize ${s}x$s -unsharp 0x0.6+0.5+0 -strip "PNG32:$to/icon-$s.png"; done

set="$work/icon.iconset"; mkdir -p "$set"
for s in 16 32 128 256 512; do
    for k in 1 2; do
        n=$((s * k)); name="$set/icon_${s}x$s$([[ $k == 2 ]] && echo @2x || true).png"
        if ((n <= 32)); then magick "$work/small.png" -resize $((n * 7 / 8))x -background none -gravity center -extent ${n}x$n "PNG32:$name"
        else magick "$to/icon-1024.png" -filter Lanczos -resize ${n}x$n "PNG32:$name"; fi
    done
done
iconutil -c icns "$set" -o "$to/icon.icns"
# Windows: a list of PNG files.
python3 -I - "$to" <<'P'
import struct, sys
sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
data = [open(f"{sys.argv[1]}/icon-{s}.png", "rb").read() for s in sizes]
at = 6 + 16 * len(sizes)
head = struct.pack("<HHH", 0, 1, len(sizes))
for size, png in zip(sizes, data):
    head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(png), at)
    at += len(png)
open(f"{sys.argv[1]}/icon.ico", "wb").write(head + b"".join(data))
P

# Tray. macOS colors a black shape by itself; a dot for recording is cut out of it. Others get the small icon with a colored dot.
for state in ready playing recording; do
    rsvg-convert -w 44 -h 44 "tools/icon/menubar-$state.svg" -o "$to/menubar-$state.png"
done
magick "$work/small.png" -filter Lanczos -resize 64x64 -strip "PNG32:$to/tray-ready.png"
dot() { magick "$to/tray-ready.png" -fill white -draw 'circle 47,47 47,31' -fill "$1" -draw 'circle 47,47 47,34' -strip "PNG32:$to/tray-$2.png"; }
dot '#22c55e' playing; dot '#dc2626' recording
ls -l "$to"
