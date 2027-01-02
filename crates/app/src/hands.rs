// SPDX-License-Identifier: GPL-3.0-or-later
//! Playing notes: MIDI keyboards, the keys at the side of the piano roll, and recording them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use dawcast_core::{Instrument, PluginFormat, Sounding, gain};
use dawcast_engine::{Keyboards, OutputSettings, Struck, Voice};
use dawcast_host::{Found, Status};

use crate::app::App;

#[derive(PartialEq)]
struct Setup {
    track: u64,
    instrument: Instrument,
    player: Option<u64>,
    output: Option<String>,
}

#[derive(Default)]
pub struct Hands {
    pub keys: Keyboards,
    out: Option<(Setup, dawcast_engine::Hands)>,
    /// A problem is only told once.
    failed: bool,
    /// Notes are recorded from this frame on.
    pub from: Option<u64>,
    /// The key that is tried out on the screen, and when it ends.
    trying: Option<(u8, Instant)>,
    /// Every instrument that is installed.
    pub installed: Vec<Found>,
}

impl App {
    /// The track that a keyboard plays: the one in the piano roll, or that of the chosen clip.
    pub fn played_track(&self) -> Option<u64> {
        let clip = self.roll.as_ref().map(|r| r.clip).or(self.chosen)?;
        self.project.tracks.iter().find(|t| t.instrument.is_some() && t.clips.iter().any(|c| c.id == clip)).map(|t| t.id)
    }

    /// A plugin can't play the tracks and the keyboard at once, so the tracks take the keys along.
    pub fn keys_for_player(&self) -> Option<(u64, Keyboards)> {
        let id = self.played_track()?;
        let t = self.project.tracks.iter().find(|t| t.id == id)?;
        (t.player.is_some() && (self.hands.keys.ready() || self.hands.from.is_some())).then(|| (id, self.hands.keys.clone()))
    }

    /// To be called before the tracks begin to play.
    pub fn free_plugin(&mut self) {
        self.hands.out.take_if(|o| o.0.player.is_some());
    }

    /// Sounds a key for a moment.
    pub fn try_key(&mut self, key: u8, velocity: u8) {
        if self.options.play.is_some() { return }
        if self.hands.trying.is_some_and(|t| t.0 == key) {
            self.hands.trying = Some((key, Instant::now() + Duration::from_millis(250)));
            return;
        }
        self.end_trying();
        self.hands.keys.play(0, key, velocity);
        self.hands.trying = Some((key, Instant::now() + Duration::from_millis(250)));
    }

    fn end_trying(&mut self) {
        if let Some((key, _)) = self.hands.trying.take() { self.hands.keys.play(0, key, 0) }
    }

    /// In every frame.
    pub fn run_hands(&mut self) {
        if self.hands.trying.is_some_and(|t| t.1 <= Instant::now()) { self.end_trying() }
        let wanted = self.played_track().and_then(|id| {
            let t = self.project.tracks.iter().find(|t| t.id == id)?;
            let soon = self.hands.keys.touched().is_some_and(|t| t < Duration::from_secs(20));
            let player = t.player.as_ref().map(|i| i.id);
            let free = player.is_none() || self.player.is_none();
            let awake = (soon || self.hands.keys.ready()) && self.options.play.is_none() && self.options.record.is_none();
            let setup = Setup { track: id, instrument: t.instrument?, player, output: self.recorder.settings.output.clone() };
            (free && awake).then_some((setup, if t.mute { 0.0 } else { gain(t.gain) * gain(self.project.master_gain) }))
        });
        let Some((setup, volume)) = wanted else {
            self.hands.out = None;
            if self.player.is_none() && self.played_track().is_none() { self.hands.keys.clear() }
            return;
        };
        if self.hands.out.as_ref().is_none_or(|o| o.0 != setup) {
            self.hands.out = None;
            let voice = match setup.player {
                None => Voice::Own(setup.instrument),
                Some(id) => match self.running(id).filter(|r| r.status() == Status::Ready) { Some(r) => Voice::Plugin(r.clone()), None => return },
            };
            #[cfg(test)]
            if self.pretend_keys { return }
            let output = OutputSettings { device: setup.output.clone(), ..Default::default() };
            match dawcast_engine::Hands::start(self.hands.keys.clone(), voice, &output, volume) {
                Ok(h) => (self.hands.out, self.hands.failed) = (Some((setup, h)), false),
                Err(e) if !self.hands.failed => {
                    self.hands.failed = true;
                    self.complain(format!("The keyboard can't be heard: {e:#}"));
                }
                Err(_) => {}
            }
        }
        if let Some((_, h)) = &self.hands.out { h.set_volume(volume) }
    }

    /// Records what is played on a keyboard into the notes that are open, from the playhead on.
    pub fn record_keys(&mut self) {
        self.stop();
        self.hands.from = Some(self.playhead());
        self.hands.keys.start_take();
        self.follow = true;
        self.play_when_ready();
        if !self.hands.keys.ready() { self.complain("No MIDI keyboard is connected. Plug one in, or click the keys at the left.") }
    }

    /// Part of `stop`, while the clock of the player is still there.
    pub fn end_keys(&mut self) {
        let Some(from) = self.hands.from.take() else { return };
        let took = self.hands.keys.end_take();
        let now = self.playhead() as f64;
        let places: Vec<(Struck, Option<i64>)> = took.into_iter().map(|s| (s, self.place_at(s.at))).collect();
        self.write_keys(from, now, &places);
    }

    pub fn write_keys(&mut self, from: u64, now: f64, struck: &[(Struck, Option<i64>)]) {
        let Some(track) = self.played_track() else { return };
        let (mut down, mut played) = (HashMap::<u8, (f64, u8)>::new(), Vec::new());
        for (s, place) in struck.iter().filter(|s| s.0.key < 128) {
            let Some(at) = place.map(|p| p as f64) else { continue };
            if let Some((from, velocity)) = down.remove(&s.key) { played.push(Sounding { from, to: at, key: s.key, velocity }) }
            if s.velocity > 0 { down.insert(s.key, (at, s.velocity)); }
        }
        played.extend(down.into_iter().map(|(key, (from, velocity))| Sounding { from, to: now.max(from + 1.0), key, velocity }));
        // A little early is meant for the first beat; what was played while it counted isn't.
        let early = self.project.tempo_at(from).beat(self.project.rate) / 4.0;
        played.retain(|s| s.from > from as f64 - early);
        played.iter_mut().for_each(|s| (s.from, s.to) = (s.from.max(from as f64), s.to.max(from as f64 + 1.0)));
        if played.is_empty() { return self.say("No notes were played") }
        self.remember();
        let new = self.project.record_notes(track, &played);
        if let Some(r) = &mut self.roll {
            let here = new.iter().find(|n| n.0 == r.clip).or(new.first());
            if let Some((clip, notes)) = here { (r.clip, r.chosen) = (*clip, notes.clone()) }
        }
        let n = played.len();
        self.say(if n == 1 { "Recorded 1 note".into() } else { format!("Recorded {n} notes") });
        self.changed();
    }

    /// Plays a track's notes with a plugin, or with the built-in instrument.
    pub fn choose_player(&mut self, track: u64, plugin: Option<&Found>) {
        self.keep_settings();
        self.remember();
        self.hands.out = None;
        self.project.set_player(track, plugin.map(|f| (f.format, f.id.as_str(), f.name.as_str())));
        self.after_history();
        if plugin.is_some_and(|f| f.format != PluginFormat::Mc1) { self.say("Click the name of the instrument to open its window") }
    }

    /// A new track, and a first pattern of one bar at the playhead.
    pub fn add_instrument(&mut self, i: Instrument) {
        self.remember();
        let track = self.project.add_instrument(i);
        self.new_notes(track, self.playhead());
    }

    /// An empty pattern of one bar, from the bar at `at` on.
    pub fn new_notes(&mut self, track: u64, at: u64) {
        let times = self.project.times();
        let (_, beat) = times.bar(at as f64);
        let start = times.frame(beat);
        let beats = times.at(start).tempo.beats;
        if let Some(c) = self.project.add_notes(track, start.round() as u64, beats, Vec::new()) { self.open_roll(c) }
        self.changed();
    }

    /// Every part of a MIDI file on a track of its own, from the bar at the playhead on.
    pub fn add_midi(&mut self, file: &std::path::Path) {
        let m = match dawcast_engine::read_midi(file) {
            Ok(m) => m,
            Err(e) => return self.complain(format!("{e:#}")),
        };
        self.remember();
        let empty = self.project.length() == 0;
        if empty && let Some(t) = m.tempo { self.project.set_tempos(t, m.tempos.clone()) }
        let times = self.project.times();
        let start = times.frame(times.bar(if empty { 0.0 } else { self.playhead() as f64 }).1).round() as u64;
        let (count, mut first) = (m.parts.len(), None);
        for p in m.parts {
            let track = self.project.add_instrument(p.instrument);
            if let Some(n) = p.name { self.project.tracks.iter_mut().filter(|t| t.id == track).for_each(|t| t.name.clone_from(&n)) }
            let bar = times.at(start as f64).tempo.beats.max(1);
            let end = p.notes.iter().map(|n| n.at + n.length).fold(0.0, f64::max);
            let bars = (end / f64::from(bar) - 1e-6).ceil().max(1.0) as u32;
            let clip = self.project.add_notes(track, start, bars * bar, p.notes);
            first = first.or(clip);
        }
        (self.chosen, self.fit) = (first, true);
        self.after_history();
        let tracks = if count == 1 { "1 track".into() } else { format!("{count} tracks") };
        self.say(if empty || (m.tempo.is_none_or(|t| t == self.project.tempo) && m.tempos.is_empty()) { format!("Added {tracks} of notes") } else { format!("Added {tracks} of notes. They follow the tempo of this song, not that of the file.") });
    }

    pub fn save_midi(&mut self) {
        let Some(file) = rfd::FileDialog::new().set_directory(crate::keep::projects()).add_filter("MIDI file", &["mid"]).set_file_name("Song.mid").save_file() else { return };
        match dawcast_engine::write_midi(&file, &self.project) {
            Ok(()) => self.say(format!("Saved {}", file.display())),
            Err(e) => self.complain(format!("{e:#}")),
        }
    }
}

