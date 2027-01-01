# Mcaster1DAWCast

Digital audio workstation in Rust. Plan and decisions: `docs/PLAN.md`. Notes that don't belong in this public repo: `docs/NOTES.local.md`.
The C++ app in `../Mcaster1DAWCast_OLD` is a read-only reference and holds the old history. Never push from there.

## State: phase 0, 2.0.1-alpha

Works: files on tracks (WAV, AIFF, FLAC, MP3, M4A, Ogg Vorbis), moving, splitting, undo, volume, pan, mute, solo, AU and VST3 on the
master, silent and audible playback, projects, WAV export in 16, 24 and 32 bit through the plugins.
Open: LANDR audibly mastering a song (needs the license key entered), trying the window by hand.
Limits for now: whole files are kept in memory; Opus can't be read; projects are always 48 kHz; no recording.

## Commands

    cargo test -p dawcast-core -p dawcast-engine -p mcaster1dawcast
    cargo test -p dawcast-host --test hosting                     # real Audio Units in their own processes
    cargo build --release
    B=target/release/mcaster1dawcast
    $B song.wav --plugin aufx:Mstr:LNDR --render out.wav          # export without a window; check with ffprobe
    $B song.wav --play 12 --shot out.png --size 1147x667          # silent; counts missing frames, saves a picture

## Layout

- `core`: project and undo. `engine`: decoding, mixing, playing, export; playing and export share `mix` and `master`.
- `host`, `audio`: copied from Mcaster1MovieMate on 2027-01-01. `engine/src/resample.rs` is from Mcaster1DSPEncoder2, the decoder from
  Mcaster1PodBooth. Never change those projects from here.
- `app`: the window. `brand.rs` has all colors, `controls.wgsl` the 3D models, `timeline.rs` the tracks.

## Rules

- No AI attribution in commits. No backup files. Nothing is done without printed proof.
- The audio callback never allocates, locks, logs or panics. No FFmpeg in the product.
- No control without a working function. One light theme; colors only from `brand.rs`, whose test checks contrast.
- `brand::SCALE` sizes the whole interface. Dave wants it compact (2027-01-01).
- Every control has a tooltip and a name for screen readers. Nothing overlaps at 1147 x 667.
- Plugin IDs of our own effects never contain a maker's brand.
- Never change a device's sample rate. Test runs are silent and stay in the background.
