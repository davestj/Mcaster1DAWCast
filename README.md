# Mcaster1DAWCast

A digital audio workstation in Rust: multitrack, loops, wave editing and mastering in one program.

**An early alpha, rewritten from scratch.** Downloads for macOS, Windows and Linux: <https://mcaster1.com/mcaster1dawcast/>.

- **Works today:** many tracks, recording over what plays, splitting, moving, trimming and fading clips, undo, Audio Unit and VST3
  effects on the master, recovery after a crash, and export as WAV, AIFF, FLAC, ALAC (macOS), MP3, M4A, Ogg Opus, Ogg Vorbis and AAC
  with tags, cover and a loudness target.
- **Wave editor:** double click a clip to cut, paste, normalize, fade, reverse or silence it down to the single sample. Or see its
  frequencies and change only some of them. Marks, regions, a file of each region, and the same steps for many files at once. Your files never change.
- **Planned:** effects on every track, loops and MIDI, our own MC1 plugins, a mode for podcasts, publishing. See
  [docs/PLAN.md](docs/PLAN.md).

Build: Rust, then `tools/build-codecs.sh` once and `cargo build --release`. `packaging/` makes the installers, on a Mac, for all
three systems.

Part of Mcaster1, by MediaCast One. License: [GPL-3.0-or-later](LICENSE).
