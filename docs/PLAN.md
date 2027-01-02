# Mcaster1DAWCast rewrite: what we learned, and the plan

**Status:** approved by Dave on 2027-01-01. Phase 0 is being built; `CLAUDE.md` says where it stands.
**Old app, read-only reference:** `../Mcaster1DAWCast_OLD/` (C++17, Qt 6, 1.0.8-alpha)

## 1. What the old app is

A multitrack audio editor, video editor, live broadcaster and podcast publisher in one Qt program, about 118,000
lines including generated code. Development ran from February to November 2026. Its roadmap had 12 phases (DC1 to DC12).

**Stage:** alpha. Its own tracker (`docs/PLANNING.html`) still says 0 of 12 phases complete, while the README says "95%+
complete". The code is between the two: most phases were started and none was finished.

| Area | What the code does |
|---|---|
| Recording, multitrack playback, mixer, undo, project files, file export | Works, as far as the docs and history say. Not retested for this plan |
| 44 MC1 effects with their own windows | Work; tested, see section 2 |
| VST3 hosting | Works, in-process, so a crashing plugin takes the app down |
| AU hosting | Rendering code exists; another part of the same file says audio is not routed yet. Not tested |
| Automation | Saved in projects, never read during playback |
| Podcast export | **Exports silence.** `PodcastExporter.cpp` makes an empty buffer and encodes it; nothing fills it |
| Choosing a sound device | Device lists are stubs |
| Automated tests | All five files are stubs that print PASS without testing anything |
| Themes | Three were planned, two were removed, and colors are also set inside widgets |

**Why it became a mess:** video, graphics, streaming and a DAW all grew at once, a 3,391-line main window and a
3,206-line timeline hold the logic, and no test ever caught a regression.

**Keep the ideas:** the MC1 effects and presets, podcast chapters and metadata, loudness targets, the batch encoder, the
tag editor, and the forensic single-file editor (spectral view, detection markers), which fits our wave editor.

**Leave behind:** all video, transitions, lower thirds, tickers, RTMP, Qt, autotools and the theme engine.

## 2. Plugins: what we really have

| | Docs say | Found |
|---|---|---|
| MC1 effects | 52 | **44** in the registry |
| As VST3 | | **1**: Mcaster1Tuner. The other 44 are C++ classes inside the app; no other program can load them |
| As AU | | **None** of ours |

So there are no MC1 VST3 files to copy. We have to make them, and the sound code is a good base for that.

**Test, 2026-12-31:** all 44 were compiled without Qt and given 4 seconds of a steady tone at default settings. All ran, none
produced invalid numbers, and none allocated memory while processing. To fix while porting:

- **Heavy** (share of one M2 Max core): Vocal Producer Pro 38%, Granite Hall A 34%, Tidemark A 23%, Tidemark B 15%,
  Signal Hill A 9%. Most others are below 1%.
- **Clip at default settings:** Voice Lift Pro (peak 6.3), dbx 676 (4.9), Xenyx (3.5); five more go slightly over 1.0.
- **Almost silent on the tone:** Tidemark A and Vocal Producer Pro. Find out whether that is a gate or a bug.

**Installed on the development Mac**, as seen by MovieMate's Rust host: 143 Audio Units and 118 VST3 (Universal Audio 75 of each,
MeldaProduction 41 of each, Apple 26 AU, LANDR, our Tuner).

**LANDR Mastering Pro 1.1.54:** AU (`aufx:Mstr:LNDR`) and VST3 both load in MovieMate's Rust host in about 4 seconds, process
sound and open their window. The window asks for the **license key**, and sound came out unchanged. So hosting is proven and
mastering is not, until the key is entered.

## 3. Rust code we already own

All GPL-3.0-or-later, all on eframe/egui 0.38 with wgpu. This is why the rewrite does not start from zero.

| Need | Take it from |
|---|---|
| AU and VST3 hosting, each plugin in its own process | MovieMate `moviemate-plugins` |
| Tracks, clips, takes, punch-in, automation, buses, sends, undo | MovieMate `core`, `render` |
| Tempo grid, loops, stretch, ACID tags in WAV files, MIDI, piano roll, stems | MovieMate `core`, `render`, `media` |
| Recording, playback clock, input monitoring | MovieMate `audio` |
| MP3, AAC, Opus, Vorbis, FLAC without FFmpeg | DSPEncoder2 codec crates |
| Live streaming | DSPEncoder2, through `player-link` |
| HTTPS PUT, SFTP and SCP upload with saved secrets | PodBooth `publish` |
| Podcast feed and episodes | DSPEncoder2 `podcast` |
| Signed installers, update check | MovieMate `packaging` |

MovieMate's rules say it shares no code with other apps. So we **copy** what we need, note where it came from, and never
change MovieMate from here.

## 4. What we build

A pure audio workstation: ACID's loops and tempo with Sound Forge's sample-level editing, on one engine and one project.
Double-clicking a clip on the timeline opens it in the wave editor.

### Four modes

A mode changes what is on screen, never the project. Switching loses nothing.

| Mode | For | Shows |
|---|---|---|
| **Basic** | Record, cut, fade, export | A few tracks, large buttons, one-click clean-up and loudness |
| **Podcaster** | Podcast and vodcast sound, live shows | Host and guest tracks, soundboard, auto-ducking, chapters, show notes, loudness target, ON AIR through DSPEncoder2 |
| **Pro** | Music, editing, mastering | Multitrack, loops, MIDI, mixer, plugins, automation, wave editor, mastering |
| **Publishing** | Getting it out | Export formats, tags, cover, destinations, upload queue, history |

### Wave editor

Zoom to single samples and draw them; cut, paste, trim, silence, reverse, normalize, fades, DC offset; spectral view with
selection by frequency; regions and markers; batch processing; loudness and true-peak meters. Edits are a list over the original,
so undo is unlimited and the source file never changes until you export.

### Mastering, with LANDR first

A chain of its own on the master track: LANDR, then our limiter and meters. "Play the loudest part" finds the loudest passage
and loops it, because LANDR asks for exactly that. Compare before and after at equal loudness. LANDR's settings are
saved in the project, and export renders through it. The user's license stays in LANDR's own files; we never store or ship it.

### MC1 plugins

Port the 44 effects to one Rust crate and check each against the C++ output. The same code is built into the app and
packaged as **MC1 ...** VST3, then AU, so they also work in Reaper, GarageBand (AU) and others.

### Video

MovieMate does it. We import the sound of a video and hand the finished mix back at the same length and start time.

### Saving and exporting

WAV (16, 24, 32-bit float), AIFF, FLAC, MP3, Ogg Vorbis, Ogg Opus, M4A (AAC and ALAC) and AAC, each with sample rate, bit rate,
dither, loudness target, tags and cover. Whole project, selection, regions or stems, several formats at once. Every format
is checked with an outside decoder.

### Publishing (last)

| Destination | How |
|---|---|
| Any server | HTTPS PUT, SFTP, SCP (code exists in PodBooth) |
| WordPress | REST API with an application password: upload media, create the post |
| Our own blog | Through its admin API |

Everything goes up as a **draft** unless you choose Publish. Passwords and tokens go in the macOS keychain.

## 5. Design: one theme

From mediacast.one/press.php and its live style sheet. One theme, built in, no theme engine. Light work areas inside an
MC1 Navy frame.

| Color | Hex | Use |
|---|---|---|
| Corp Blue | `#1565c0` | Main color: selection, active controls, links, text accents |
| MC1 Gold | `#ffc42e` | Main accent: playhead, current mode, key actions, on navy |
| MC1 Navy | `#0d2342` | Top bar, transport, mixer frame, text on gold |
| Mcaster Blue | `#0ea5e9` | Waveforms, focus, highlights |
| Mcaster Cyan | `#06b6d4` | MIDI, second waveform color |
| DNAS Green | `#22c55e` | Play, connected, healthy level |
| Red | `#ef4444` | Record, ON AIR, clipping only |

- **Contrast, calculated:** gold (1.6), green (2.3), cyan (2.4) and Mcaster Blue (2.8) are too weak for text on white; 4.5 is
  needed. On white they are fills and shapes, and text is navy (15.7) or Corp Blue (5.8). On navy, all four are readable.
- **3D:** wgpu. Knobs, faders, meters and transport buttons are modelled and lit, sharp at Retina size; a 3D spectrum view; an
  own hero picture for each MC1 plugin. Graphics never run on the audio thread, and can be turned down.
- **Fits every size:** tested at 1147 x 667, a small laptop screen, and up. Nothing overlaps or is cut off; a test checks it.
- Every control has a tooltip and a name for screen readers. Colors come from one file, never from widgets.
- Type: system font, headings 800, subheadings 600; SF Mono for time and levels.

## 6. Structure

| Crate | Does |
|---|---|
| `core` | Project, tracks, clips, edits, undo. No sound, no window |
| `engine` | Playback, mixing, recording, automation, delay compensation |
| `wave` | Wave editor edits, spectral view, peaks |
| `fx` | The 44 MC1 effects |
| `fx-plugin` | The same as VST3 and AU |
| `host` | AU and VST3 plugins, each in its own process |
| `codecs` | Reading and writing files |
| `podcast` | Episodes, chapters, loudness, feed |
| `publish` | PUT, SFTP, SCP, WordPress, our blog |
| `onair` | Link to DSPEncoder2 |
| `ui`, `app` | Theme and 3D controls; the window and modes |

**Rules:** the audio callback never allocates, locks, logs or panics. No FFmpeg, as in DSPEncoder2. No button without a
working function behind it. Nothing is done without printed proof. No backup files, no AI attribution.

## 7. Phases

Each phase ends with something usable and a test that has to pass.

| | Phase | Done when |
|---|---|---|
| 0 | **Risky parts.** Window in the new theme with 3D controls; engine plays tracks; licensed LANDR on the master | LANDR audibly masters a song here, and the exported file contains it |
| 1 | **Basic mode.** Devices, recording, clips, fades, undo, save, recovery, export to every format in section 4 | Every format checked with `ffprobe` and decoded back; one hour of recording without a gap |
| 2 | **Wave editor.** Section 4, including spectral view and batch | Edits are exact to the sample; a 2-hour file scrolls smoothly |
| 3 | **Pro mode: mixer and plugins.** (done in 2.0.8; a session with LANDR, UA and Melda together is still to be tried) Buses, sends, automation, delay compensation, all installed AU and VST3 | A session with LANDR, UA and Melda plugins sounds the same exported as played; a crashed plugin does not stop playback |
| 4 | **MC1 plugins.** All 45 are in the program since 2.0.9, with faults fixed, and VST3 and AU since 2.0.18. Port all 44, fix section 2, presets, hero windows, VST3 then AU | Each matches the C++ version or the difference is intended; they load in Reaper, and the AUs pass `auval` |
| 5 | **Loops and MIDI.** Tempo grid, stretch, pitch, loop painting, piano roll, instruments | Loops stay in time for 10 minutes across tempo changes |
| 6 | **Podcaster mode.** (since 2.0.12: a track and microphone for everyone, ducking, chapters, notes, loudness; since 2.0.14 the soundboard; live through DSP Encoder 2 since 2.0.16) Soundboard, ducking, chapters, loudness, live through DSPEncoder2 | A real episode at -16 LUFS with chapters; a stream from a local DNAS plays in `ffplay` |
| 7 | **Release.** Help, signed and notarized Mac installer, update check; then Windows and Linux | Installs and works on a clean Mac |
| 8 | **Publishing mode.** All destinations, queue, history | A draft episode on a test blog post and on a test WordPress plays back from the server |

Order since 2027-01-02 (Dave): too loud exports and the update check (2.0.15), live shows, Basic mode and help, MC1 effects as VST3 and
AU, Guitar Mode with GuitarSmith, loops and MIDI, publishing. No packages or releases until loops and MIDI begin; tests by hand wait until everything is developed.

MC1 plugins come after hosting, because the host is how we test them.

## 8. Overlap to keep in mind

- **PodBooth** already records, edits and publishes podcasts with cameras. It stays the quick studio; DAWCast is for deep
  editing and mastering, and should open PodBooth shows.
- **Studio 2** is the live broadcast suite. DAWCast goes on air but has no decks, AutoDJ or schedules.

## 9. Decided (Dave, 2027-01-01)

1. **Plugin names stay.** They are modelled on hardware Dave owns. If licensing ever requires it, they are renamed to
   "MC1 Name" or "Mcaster1 - Name" without the maker's brand. So that stays possible, the permanent plugin IDs contain no
   brand: names can change after release, IDs cannot.
2. **This repository starts fresh.** The C++ app is no longer in it.
3. **Publishing comes last.** First a true DAW that saves and exports to any format.

## Guitar Mode and MC1 - GuitarSmith (Dave, 2027-01-02)

A mode for recording guitar and bass, and an open source plugin with amps, pedals, microphones and rooms, in 3D. It begins after the MC1
effects are VST3 and AU, as it stands on the same base, and runs inside the program and as VST3 and AU.

1. **Guitar Mode.** Guitar or bass session, any USB interface, level match, tuner, metronome, count-in, hearing yourself through the amp.
   The clean signal is recorded, so the amp can be changed later.
2. **Core.** The four amps of Mcaster1Tuner (`tuner-dsp/src/amp`, solved from their circuits; copy, never change them there), two bass amps,
   cabinets, two microphones that can be moved.
3. **Pedals** on a board, in any order: tuner, gate, compressor, boost, overdrive, distortion, fuzz, wah, chorus, phaser, tremolo, delay,
   reverb, octave.
4. **Rooms:** bedroom, living room, hallway, classroom, auditorium, studios, and the place in them.
5. **3D scene:** amps, pedals, microphones and rooms that look real and are turned, dragged and plugged in by hand.
6. **More tone:** captures of Neural Amp Modeler, cabinet files of the user, more amps, presets by style.

Done on 2027-01-02, 2.0.19 and 2.0.20, except for ASIO on Windows, and not yet played with a real guitar. Loops are in 2.0.20; notes, MIDI
and tempo changes within a song in 2.0.21 (no pitch bend yet). Publishing is in 2.0.22, tried with servers
on this computer but not yet with a real WordPress site or the live blog. ASIO is in 2.0.23,
tried with a stand-in for a driver, not yet with a real interface.

Goals: under 10 ms from string to ear, with ASIO on Windows; names of our own for amps, pedals and studios, never a maker's; the sound is
judged by Dave in a blind comparison.
