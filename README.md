# Mcaster1DAWCast

A digital audio workstation in Rust: multitrack, loops, wave editing and mastering in one program.

**An early alpha, rewritten from scratch.** Downloads for macOS, Windows and Linux: <https://mcaster1.com/mcaster1dawcast/>.

- **Works today:** many tracks, recording over what plays, splitting, moving, trimming and fading clips, undo, a mixer
  with buses and sends, Audio Unit and VST3 effects on tracks, buses and the master, recovery after a crash, and export as WAV, AIFF, FLAC, ALAC (macOS), MP3, M4A, Ogg Opus, Ogg Vorbis and AAC
  with tags, cover and a loudness target.
- **Wave editor:** double click a clip to cut, paste, normalize, fade, reverse or silence it down to the single sample. Or see its
  frequencies and change only some of them. Marks, regions, a file of each region, and the same steps for many files at once. Your files never change.
- **MC1 - GuitarSmith:** six amps worked out from their circuits, 14 pedals, five microphones, nine rooms, captures of Neural Amp Modeler and your own cabinet files
- **46 MC1 effects, built in on all systems:** equalizers, compressors, tube and console channels, microphones, reverbs, delay, pitch, studios,
  enhancers and podcast tools, each with its own 3D front. One can make music step back while another track talks.
- **Plugins are easy to find:** search, or show only one maker, type or format.
- **Automation:** faders, pans, sends and effects follow lines along the song, drawn by hand or written by moving them while it plays.
- **Podcasts:** host, guests and music on tracks with effects that fit, everyone recorded at once, music that steps back, a soundboard, chapters and notes in
  the exported file, -16 LUFS.
- **Planned:** loops and MIDI, MC1 effects as plugins for other programs, live shows, publishing. See
  [docs/PLAN.md](docs/PLAN.md).

Recordings, projects and settings are in `~/Mcaster1DAWCaster`, and on Windows in `C:\Program Files\Mcaster1\Mcaster1DAWCaster`.

Build: Rust, then `tools/build-codecs.sh` once and `cargo build --release`. `packaging/` makes the installers, on a Mac, for all
three systems.

Part of Mcaster1, by MediaCast One. License: [GPL-3.0-or-later](LICENSE).
