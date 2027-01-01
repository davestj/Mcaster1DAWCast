# Mcaster1DAWCast

Digital audio workstation in Rust. Plan and decisions: `docs/PLAN.md`. Notes that don't belong in this public repo: `docs/NOTES.local.md`.
The C++ app in `../Mcaster1DAWCast_OLD` is a read-only reference and holds the old history. Never push from there.

## State: phase 0, 2.0.3-alpha

Works: files on tracks (WAV, AIFF, FLAC, MP3, M4A, Ogg Vorbis and Opus), moving, splitting, trimming, fades, undo, volume, pan,
mute, solo, recording while the rest plays, choice of devices, AU and VST3 on the master, projects, recovery after a crash, export
as WAV, AIFF, FLAC, ALAC, MP3, M4A, Opus, Vorbis and AAC with tags and cover.
Open: LANDR audibly mastering a song (needs the license key entered). Of phase 1: one hour of recording without a gap, a loudness
target, whether a take lands exactly on the beat (needs a cable or a person), trying mouse and keyboard by hand.
Limits for now: whole files are kept in memory; projects are always 48 kHz; exported WAV and M4A end at 4 GB.

## Commands

    cargo test -p dawcast-core -p dawcast-engine -p mcaster1dawcast
    cargo test -p dawcast-host --test hosting                     # real Audio Units in their own processes
    tools/build-codecs.sh                                         # once, before the first build
    cargo build --release
    B=target/release/mcaster1dawcast
    $B song.wav --plugin aufx:Mstr:LNDR --render out.wav          # export without a window; check with ffprobe
    $B song.wav --play 12 --shot out.png --size 1147x667          # silent; counts missing frames, saves a picture

    DAWCAST_HOME=/tmp/x $B a.wav --input "Loopback Audio" --record 8 --shot out.png    # never the user's settings or microphone

## Layout

- `core`: project and undo. `engine`: decoding, mixing, playing, export; playing and export share `mix` and `master`.
- `host`, `audio`: copied from Mcaster1MovieMate on 2027-01-01. `engine/src/resample.rs` is from Mcaster1DSPEncoder2, the decoder from
  Mcaster1PodBooth. Never change those projects from here.
- `codec`, `aac`, `flac`, `mp3`, `opus`, `ogg`, `vorbis`, `link.rs`: from Mcaster1Studio2 on 2027-01-01; added here: `first_again`,
  `mp3::Encoder::for_file`, `aac::Encoder::lossless`. `engine/src/formats.rs` writes the files, `tags.rs` what players show.
- `app`: the window. `brand.rs` has all colors, `controls.wgsl` the 3D models, `timeline.rs` the tracks,
  `record.rs` recording and devices, `keep.rs` settings and recovery (`~/.mcaster1/Mcaster1DAWCast2`).

## Rules

- No AI attribution in commits. No backup files. Nothing is done without printed proof.
- The audio callback never allocates, locks, logs or panics. No FFmpeg in the product.
- No control without a working function. One light theme; colors only from `brand.rs`, whose test checks contrast.
- `brand::SCALE` sizes the whole interface. Dave wants it compact (2027-01-01).
- Every control has a tooltip and a name for screen readers. Nothing overlaps at 1147 x 667.
- Plugin IDs of our own effects never contain a maker's brand.
- Never change a device's sample rate. Test runs are silent and stay in the background.
