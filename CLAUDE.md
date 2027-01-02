# Mcaster1DAWCast

Digital audio workstation in Rust. Plan and decisions: `docs/PLAN.md`. Notes that don't belong in this public repo: `docs/NOTES.local.md`.
The C++ app in `../Mcaster1DAWCast_OLD` is a read-only reference and holds the old history. Never push from there.

## State: phase 3 done, 2.0.23-alpha

Works: files on tracks (WAV, AIFF, FLAC, MP3, M4A, Ogg Vorbis and Opus), moving, splitting, trimming, fades, undo, volume, pan,
mute, solo, recording while the rest plays, choice of devices, mixer with buses and sends, AU and VST3 on tracks, buses and the master, projects, recovery after a crash, export
as WAV, AIFF, FLAC, ALAC, MP3, M4A, Opus, Vorbis and AAC with tags and cover.
Wave editor: select, cut, copy, paste, delete, silence, normalize, gain, fades, reverse, DC offset, ends to zero crossings, hearing only the clip,
spectrum with changes to only some frequencies, marks and regions, a file of each region, many files at once, loudness and true peak.
MC1 effects: all 46 in Rust, built into the program on all systems, each with a 3D front and a test of its job (`mc1/tests/jobs.rs`), and as VST3 and AU for other programs (`crates/plugins`). Bleed Suppressor and Stinger Bed listen to another track (`Insert.key`).
The list of plugins filters by maker, type and format; types of installed ones are told from what they say or their names (`find::kind`). A change of plugins or buses restarts playing.
Automation of faders, pans, sends, our effects and AU/VST3 parameters. Lines stay where they are when clips move; no curves, only straight lines.
LANDR masters into exported files (2027-01-02: -17.7 to -6.4 LUFS, with Dave's own settings). Open of phase 1: long recordings (later, with an external drive), whether a take lands exactly on the beat (needs a cable or a person).
Limits for now: every edit renders the whole file again, in the window's thread; whole files are kept in memory; projects are always 48 kHz; exported WAV and M4A end at 4 GB.

## Commands

    cargo test -p dawcast-core -p dawcast-engine -p mc1 -p mcaster1dawcast
    cargo test -p dawcast-host --test hosting                     # real Audio Units in their own processes
    tools/build-codecs.sh                                         # once, before the first build
    cargo build --release
    B=target/release/mcaster1dawcast
    $B song.wav --plugin aufx:Mstr:LNDR --render out.wav          # export without a window; check with ffprobe
    $B --effects                                                  # do all MC1 effects run in this program?
    $B song.wav --play 12 --shot out.png --size 1147x667          # silent; counts missing frames, saves a picture

    DAWCAST_HOME=/tmp/x $B a.wav --input "Loopback Audio" --record 8 --shot out.png    # never the user's settings or microphone

## Release (paused by Dave until loops and MIDI, 2027-01-02; order of work in `docs/PLAN.md`)

1. Raise the version in `Cargo.toml`, `VERSION.txt` and here, commit, push. `gh run watch`: tests on three systems.
2. `packaging/macos/package.sh`, `packaging/debian/package.sh`, `packaging/windows/package.sh`: signed installers in `dist/`. The
   Windows one opens a window for the PIN of the YubiKey; only Dave types it.
3. In `../ansible`: `pull-dawcast.yml`, then `deploy-dawcast.yml -e '{"notes": "..."}'`. The page is `html/mcaster1dawcast/`.

## Layout

- `tools/icon/make.sh` draws the app icon (a 3D model in `draw.rs`, in the style of the sister apps) and makes all files in `assets/icon`.
  `app/src/tray.rs`: the icon in the menu bar or beside the clock; `--tray` shows it in runs for tests.

- `app/src/tests.rs`: tests that use the window with a pointer and a keyboard. Every new control or gesture gets one.

- `core/src/edit.rs`: edits as a list over the file (`Source`), one for each clip; `engine/src/edit.rs` carries them out, `app/src/wave.rs` is the window.
- `engine/src/spectrum.rs`: picture of frequencies and changes to a band; `app/src/spectrum.rs` shows it. `batch.rs` in both: many files.
- `core`: project and undo. `engine`: decoding, mixing, playing, export; playing and export share `desk.rs`, the mixer.
- `mc1`: our own effects, without knowledge of the program. Values are a list in `Insert.state`; new parameters only at its end.
  `app/src/mixer.rs` has the strips and the choice of plugins, `app/src/effects.rs` the windows of our effects, `panels.rs` their fronts
  (`look` says plate, knobs and display of each; pictures are measured with `mc1::answer`, `tail` and `wave`).
  In `mc1`, `kit.rs` has what effects share, `all()` lists them. `Warm` keeps highs; don't mix bands that were delayed differently.
- `core/src/show.rs`, `app/src/podcast.rs`: Podcaster mode (`keep::Mode`): tracks with a role stay when empty, everyone with a microphone is
  recorded into a file of their own, `add_take` replaces what was there. Voices go to the bus "Voices", which Stinger Bed listens to. Chapters
  and notes are in the project and in exported files (`tags.rs`). `--podcast` begins with a new show.
  `app/src/board.rs`: the soundboard. `Project::hit` puts a pad's sound on the track with `Role::Sounds` at `Player::ahead`; `--hit` in test runs.
- Live shows: `engine/src/live.rs` mixes the tracks once more with the microphones in it (`Desk::run_live`), in time with `Player::place_at`;
  `app/src/air.rs` sends that to DSP Encoder 2 through `player-link` (from Mcaster1DSPEncoder2, keep the protocol the same). `--air` in
  test runs, with `MC1ENC_DATA_DIR` set to a folder of their own, or the sound goes to Dave's encoder.
- `mc1/src/smith`: MC1 - GuitarSmith. `amp` is from Mcaster1Tuner (never change it there): amps worked out from their circuits, built beside
  the sound by a `Workshop`. `front/src/smith.rs` is its front, `stage.rs` and `stage.wgsl` the 3D scenes. `Effect::exact` is for files.
  Captured amps (`nam-rs`) and cabinets lie in `Amp captures` and `Cabinets` of the data folder; a value is a number made from the file name
  (`files.rs`), so that it travels like every other value. `MC1_CAPTURE=x.nam cargo test -p mc1 --test files` tries a real one.
- `app/src/guitar.rs`: Guitar Mode. `engine/src/through.rs` plays the input through the effects of the track, beside the player; the clean
  guitar is recorded. Metronome and count-in are in `Player` (`Beat`), only for the ear. `Project::tempo` is the song's. `--guitar` in test runs
  prints the delay.
- `core/src/loops.rs`: loops (`Clip::repeat`, in beats), pitch and `set_tempo`. Stretched sound is the last edit of a `Source` (`Change::Fit`), made by
  `engine/src/stretch.rs`, which leaves drum hits as they are. `app/src/song.rs` has the controls.
- `core/src/times.rs`: `Project::times()` goes from beats to frames and back over all tempos; never multiply by `tempo.beat()` for a place in the song.
  Audio loops have one tempo each and are cut where it changes (`cut_loops`, `settle_loops`); notes go across.
- `core/src/notes.rs`: clips with notes (`Clip::notes`, `repeat` is the pattern's length), on tracks with `Track::instrument`, played by
  `engine/src/synth.rs` or the plugin in `Track::player`. `engine/src/midi.rs` reads and writes files. `app/src/roll.rs` is the piano roll (`--notes`),
  `app/src/hands.rs` and `engine/src/hands.rs` keyboards: with an output of their own, except for a plugin while the tracks play; then the
  player takes the keys along. `Project::finish` is the end with the last notes' fading. No pitch bend yet.
- `audio/src/asio`: ASIO on Windows, from Mcaster1Tuner (ids begin with `asio:`). One thread owns the driver; the input and up to three outputs share
  it. Its rate and block size are only set in the driver's own window. `fake.rs` is a driver for tests on every system.
- `publish`: SFTP, SCP and HTTPS PUT from Mcaster1PodBooth, WordPress and our blog (`blog.rs` follows `admin/api` of blog.davestj.com). Everything is a
  draft unless Public is chosen each time. `app/src/publish.rs` is the mode: places in the settings, passwords only in the keychain (in memory in
  tests and with `DAWCAST_HOME`), queue and history in `Settings/published.json`. Its tests run a real `sshd` on 127.0.0.1. `--publish` in test runs.
- `app/src/basic.rs`: Basic mode, without mixer and automation. `app/src/help.rs`: the guide; every new control or key goes into it.
  `--basic` and `--help-window` in test runs.
- `core/src/automation.rs`: lines of points (`Control`, `Lane`); `desk.rs` follows them every 64 frames, plugins in other processes every block;
  `app/src/automate.rs` draws and writes them. Move a control through `App::steer` and read it with `App::now`, never directly.
- `front`: the look that program and plugins share. `brand.rs` has all colors, `controls.wgsl` the 3D models, `panels.rs` the fronts of our effects.
- `plugins`: all MC1 effects in one VST3 (`vst.rs`) and, through `plugins-au`, as Audio Units (`au.rs`). `face.rs` draws the window, `mac.rs`, `win.rs`
  and `x11.rs` put it into the host's. Their IDs come from `About.id` and may never change. `cargo test -p mc1-plugins` runs every one in our plugin host;
  `mc1-bundle` makes the bundles. For `auval`, the component has to lie in `~/Library/Audio/Plug-Ins/Components` for a moment; take it out again.
- `host`, `audio`: copied from Mcaster1MovieMate on 2027-01-01. `engine/src/resample.rs` is from Mcaster1DSPEncoder2, the decoder from
  Mcaster1PodBooth. Never change those projects from here.
- `codec`, `aac`, `flac`, `mp3`, `opus`, `ogg`, `vorbis`, `link.rs`: from Mcaster1Studio2 on 2027-01-01; added here: `first_again`,
  `mp3::Encoder::for_file`, `aac::Encoder::lossless`. `engine/src/formats.rs` writes the files, `tags.rs` what players show.
- `app`: the window. `timeline.rs` the tracks,
  `record.rs` recording and devices, `keep.rs` settings, recovery and folders:
  `~/Mcaster1DAWCaster` with `Recordings`, `Projects` and `Settings`; on Windows `C:\Program Files\Mcaster1\Mcaster1DAWCaster`, which the
  installer makes writable for all users, or the user's folder if it isn't there (Dave, 2027-01-01).

## Rules

- No AI attribution in commits. No backup files. Nothing is done without printed proof.
- The audio callback never allocates, locks, logs or panics. No FFmpeg in the product.
- No control without a working function. One light theme; colors only from `brand.rs`, whose test checks contrast.
- `brand::SCALE` sizes the whole interface. Dave wants it compact (2027-01-01).
- Every control has a tooltip and a name for screen readers. Nothing overlaps at 1147 x 667.
- Plugin IDs of our own effects never contain a maker's brand.
- Windows of plugins are ordinary windows, never always on top (Dave, 2027-01-02). `--window` opens them in test runs; debug builds
  can't open those of JUCE plugins such as LANDR (a check in objc2), so use a release build.
- The view follows the playhead (`App::turn_page`) unless someone scrolled away; Play skips silence before the first clip.
- Never change a device's sample rate. Test runs are silent and stay in the background.
