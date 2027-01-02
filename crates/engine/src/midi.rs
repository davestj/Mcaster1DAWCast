// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading and writing MIDI files. From Mcaster1MovieMate.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use midly::num::{u4, u7, u15, u24, u28};
use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
use dawcast_core::{Instrument, Meter, Note, Project, Tempo, TempoChange};

pub struct MidiFile {
    /// What it begins with, if it says so, and all changes later on.
    pub tempo: Option<Tempo>,
    pub tempos: Vec<TempoChange>,
    pub parts: Vec<MidiPart>,
}

/// The notes of one channel of one track.
pub struct MidiPart {
    pub name: Option<String>,
    pub instrument: Instrument,
    pub notes: Vec<Note>,
}

pub fn is_midi(path: &Path) -> bool {
    path.extension().is_some_and(|e| ["mid", "midi"].iter().any(|m| e.eq_ignore_ascii_case(m)))
}

pub fn read_midi(path: &Path) -> Result<MidiFile> {
    let name = || path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let bytes = std::fs::read(path).with_context(name)?;
    parse(&bytes).with_context(name)
}

/// The built-in instrument that comes closest to a General MIDI program.
fn closest(program: u8) -> Instrument {
    match program {
        8..=15 | 112..=119 => Instrument::Bells,
        16..=23 => Instrument::Organ,
        32..=39 => Instrument::Bass,
        40..=55 | 88..=103 => Instrument::Pad,
        56..=87 => Instrument::Lead,
        _ => Instrument::ElectricPiano,
    }
}

#[derive(Default)]
struct Channel {
    program: u8,
    notes: Vec<Note>,
    /// Struck and not let go: key, beginning, velocity.
    held: Vec<(u8, f64, u8)>,
    pedal: bool,
    /// Let go while the pedal is down: numbers of notes that go on.
    ringing: Vec<usize>,
}

impl Channel {
    fn let_go(&mut self, key: u8, now: f64) {
        if let Some(i) = self.held.iter().position(|h| h.0 == key) {
            let (key, at, velocity) = self.held.remove(i);
            self.notes.push(Note { at, length: now - at, key, velocity });
            if self.pedal {
                self.ringing.push(self.notes.len() - 1);
            }
        }
    }

    fn lift(&mut self, now: f64) {
        self.pedal = false;
        for i in std::mem::take(&mut self.ringing) {
            let n = &mut self.notes[i];
            n.length = now - n.at;
        }
    }
}

fn parse(bytes: &[u8]) -> Result<MidiFile> {
    let smf = Smf::parse(bytes).context("this is not a MIDI file, or a damaged one")?;
    let Timing::Metrical(per_quarter) = smf.header.timing else { bail!("it is timed in video frames, not in beats") };
    let per_quarter = per_quarter.as_int() as f64;
    ensure!(per_quarter > 0.0, "it has no beats");
    let (mut tempos, mut meters, mut parts) = (Vec::new(), Vec::new(), Vec::new());
    for track in &smf.tracks {
        let mut ticks = 0u64;
        let mut name = None;
        let mut channels: HashMap<u8, Channel> = HashMap::new();
        for e in track {
            ticks += e.delta.as_int() as u64;
            let now = ticks as f64 / per_quarter;
            match e.kind {
                TrackEventKind::Meta(MetaMessage::Tempo(t)) if t.as_int() > 0 => tempos.push((now, 60e6 / t.as_int() as f64)),
                TrackEventKind::Meta(MetaMessage::TimeSignature(beats, unit, ..)) if beats > 0 && unit <= 5 => {
                    meters.push((now, Meter { beats: beats as u32, unit: 1 << unit }));
                }
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => {
                    // Only what can be shown.
                    let text: String = String::from_utf8_lossy(n).chars().filter(|c| !c.is_control()).take(60).collect();
                    name = Some(text.trim().to_owned()).filter(|n| !n.is_empty());
                }
                TrackEventKind::Midi { channel, message } => {
                    let c = channels.entry(channel.as_int()).or_default();
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel > 0 => {
                            // Struck again without having been let go.
                            c.let_go(key.as_int(), now);
                            c.held.push((key.as_int(), now, vel.as_int()));
                        }
                        MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => c.let_go(key.as_int(), now),
                        MidiMessage::ProgramChange { program } if c.notes.is_empty() && c.held.is_empty() => c.program = program.as_int(),
                        MidiMessage::Controller { controller, value } if controller.as_int() == 64 => {
                            if value.as_int() >= 64 { c.pedal = true } else { c.lift(now) }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        let end = ticks as f64 / per_quarter;
        let mut channels: Vec<_> = channels.into_iter().collect();
        channels.sort_by_key(|c| c.0);
        for (number, mut c) in channels {
            for key in c.held.iter().map(|h| h.0).collect::<Vec<_>>() {
                c.let_go(key, end);
            }
            c.lift(end);
            c.notes.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.key.cmp(&b.key)));
            if !c.notes.is_empty() {
                let instrument = if number == 9 { Instrument::Drums } else { closest(c.program) };
                parts.push(MidiPart { name: name.clone(), instrument, notes: c.notes });
            }
        }
    }
    ensure!(!parts.is_empty(), "there are no notes in it");
    tempos.sort_by(|a: &(f64, f64), b| a.0.total_cmp(&b.0));
    meters.sort_by(|a: &(f64, Meter), b| a.0.total_cmp(&b.0));
    Ok(MidiFile { tempo: (!tempos.is_empty() || !meters.is_empty()).then(|| tempo_at(&tempos, &meters, 0.0)), tempos: changes(&tempos, &meters), parts })
}

/// Beats here are quarter notes, so a bar of 6/8 has three. Bars that don't fit in get the nearest number.
fn tempo_at(tempos: &[(f64, f64)], meters: &[(f64, Meter)], at: f64) -> Tempo {
    let bpm = tempos.iter().rev().find(|t| t.0 <= at + 1e-6).map_or(120.0, |t| t.1);
    let meter = meters.iter().rev().find(|m| m.0 <= at + 1e-6).map_or(Meter::default(), |m| m.1);
    Tempo { bpm: bpm.clamp(*Tempo::RANGE.start(), *Tempo::RANGE.end()), beats: (meter.quarters().round() as u32).clamp(1, 32) }
}

/// Changes hold from the nearest bar on.
fn changes(tempos: &[(f64, f64)], meters: &[(f64, Meter)]) -> Vec<TempoChange> {
    let mut places: Vec<f64> = tempos.iter().map(|t| t.0).chain(meters.iter().map(|m| m.0)).filter(|a| *a > 0.0).collect();
    places.sort_by(f64::total_cmp);
    let mut now = tempo_at(tempos, meters, 0.0);
    let (mut bar, mut beat, mut all) = (0u32, 0.0, Vec::<TempoChange>::new());
    for at in places {
        let n = ((at - beat) / f64::from(now.beats)).round().max(0.0) as u32;
        let tempo = tempo_at(tempos, meters, at);
        if tempo == now { continue }
        (bar, beat) = (bar + n, beat + f64::from(n) * f64::from(now.beats));
        if bar > 0 {
            all.retain(|c| c.bar != bar);
            all.push(TempoChange { bar, tempo });
        }
        now = tempo;
    }
    all
}

/// Ticks for each quarter note in files we write.
const FINE: u16 = 960;

/// What a MIDI file is to say. All times are in beats from its beginning.
struct Song {
    tempos: Vec<(f64, f64)>,
    meters: Vec<(f64, Meter)>,
    parts: Vec<Part>,
}

struct Part {
    name: String,
    instrument: Instrument,
    notes: Vec<Note>,
}

/// The notes of all tracks that are heard, just as they are played: loops are written out.
fn song(p: &Project) -> Result<Song> {
    let times = p.times();
    let mut parts = Vec::new();
    for t in p.tracks.iter().filter(|t| p.heard(t)) {
        let Some(instrument) = t.instrument else { continue };
        let mut notes: Vec<Note> = t.sounding(&times, 0.0, f64::MAX).iter().map(|s| {
            let (from, to) = (times.beat(s.from), times.beat(s.to));
            Note { at: from, length: to - from, key: s.key, velocity: s.velocity }
        }).collect();
        notes.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.key.cmp(&b.key)));
        if !notes.is_empty() { parts.push(Part { name: t.name.clone(), instrument, notes }) }
    }
    ensure!(!parts.is_empty(), "there are no notes to write");
    let (mut tempos, mut meters) = (Vec::new(), Vec::new());
    for s in times.all() {
        tempos.push((s.beat, s.tempo.bpm));
        let meter = Meter { beats: s.tempo.beats, unit: 4 };
        if meters.last().is_none_or(|m: &(f64, Meter)| m.1 != meter) { meters.push((s.beat, meter)) }
    }
    Ok(Song { tempos, meters, parts })
}

/// The General MIDI program that stands for a built-in instrument.
fn program(i: Instrument) -> u8 {
    match i {
        Instrument::ElectricPiano => 4,
        Instrument::Organ => 16,
        Instrument::Bass => 33,
        Instrument::Lead => 81,
        Instrument::Pad => 89,
        Instrument::Bells => 14,
        Instrument::Drums => 0,
    }
}

/// Events at their ticks, those of the same tick in order of their rank.
fn track<'a>(mut events: Vec<(u32, u8, TrackEventKind<'a>)>) -> Vec<TrackEvent<'a>> {
    events.sort_by_key(|e| (e.0, e.1));
    let mut now = 0;
    let mut all: Vec<TrackEvent> = events.into_iter().map(|(at, _, kind)| TrackEvent { delta: u28::new(at - std::mem::replace(&mut now, at)), kind }).collect();
    all.push(TrackEvent { delta: u28::new(0), kind: TrackEventKind::Meta(MetaMessage::EndOfTrack) });
    all
}

fn bytes(song: &Song) -> Result<Vec<u8>> {
    let tick = |quarters: f64| (quarters * FINE as f64).round().max(0.0) as u32;
    let last = song.parts.iter().flat_map(|p| &p.notes).map(|n| n.at + n.length).fold(0.0, f64::max);
    ensure!(last * (FINE as f64) < u28::max_value().as_int() as f64, "it is too long for a MIDI file");
    let mut head: Vec<_> = song.tempos.iter().map(|(at, t)| (tick(*at), 1, TrackEventKind::Meta(MetaMessage::Tempo(u24::new((60e6 / t).round() as u32))))).collect();
    head.extend(song.meters.iter().map(|(at, m)| (tick(*at), 0, TrackEventKind::Meta(MetaMessage::TimeSignature(m.beats as u8, m.unit.ilog2() as u8, 24, 8)))));
    let mut smf = Smf::new(Header::new(Format::Parallel, Timing::Metrical(u15::new(FINE))));
    smf.tracks.push(track(head));
    // Channel 10 is for drums. With more than 15 others, some have to share.
    let mut free = (0..16).filter(|c| *c != 9).cycle();
    for p in &song.parts {
        let channel = u4::new(if p.instrument == Instrument::Drums { 9 } else { free.next().unwrap_or(0) });
        let say = |message| TrackEventKind::Midi { channel, message };
        let mut all = vec![(0, 0, TrackEventKind::Meta(MetaMessage::TrackName(p.name.as_bytes())))];
        all.push((0, 0, say(MidiMessage::ProgramChange { program: u7::new(program(p.instrument)) })));
        let mut notes: Vec<(u8, u32, u32, u8)> = p.notes.iter().map(|n| (n.key, tick(n.at), tick(n.at + n.length).max(tick(n.at) + 1), n.velocity)).collect();
        notes.sort();
        for (i, (key, on, off, velocity)) in notes.iter().enumerate() {
            // A key that is struck again is let go first.
            let next = notes.get(i + 1).filter(|n| n.0 == *key).map(|n| n.1);
            if next == Some(*on) {
                continue;
            }
            let (key, off) = (u7::new(*key), next.map_or(*off, |n| n.min(*off)));
            all.push((*on, 3, say(MidiMessage::NoteOn { key, vel: u7::new(*velocity) })));
            all.push((off, 1, say(MidiMessage::NoteOff { key, vel: u7::new(64) })));
        }
        smf.tracks.push(track(all));
    }
    let mut out = Vec::new();
    smf.write_std(&mut out)?;
    Ok(out)
}

/// All notes of the song that are heard, as the bytes of a file.
pub fn song_to_midi(p: &Project) -> Result<Vec<u8>> {
    bytes(&song(p)?)
}

pub fn write_midi(path: &Path, p: &Project) -> Result<()> {
    std::fs::write(path, song_to_midi(p)?).with_context(|| format!("{} can't be written", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_tempo_and_instruments_are_read() {
        let mut t = vec![0, 0xFF, 0x51, 3, 0x09, 0x27, 0xC0]; // 100 BPM
        t.extend([0, 0xFF, 0x58, 4, 3, 2, 24, 8]); // 3/4
        t.extend([0, 0xFF, 0x03, 4, b'L', b'o', b'w', 7]);
        t.extend([0, 0xC0, 33]); // a bass
        t.extend([0, 0x90, 40, 100, 0, 0x99, 36, 127]);
        t.extend([48, 0x99, 36, 0]); // a drum, off by velocity 0
        t.extend([0, 0xB0, 64, 127, 48, 0x80, 40, 0]); // let go with the pedal down
        t.extend([96, 0xB0, 64, 0, 0, 0xFF, 0x2F, 0]);
        let mut file = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk".to_vec();
        file.extend((t.len() as u32).to_be_bytes());
        file.extend(t);
        let m = parse(&file).unwrap();
        let tempo = m.tempo.unwrap();
        assert!((tempo.bpm - 100.0).abs() < 1e-9 && tempo.beats == 3 && m.tempos.is_empty());
        assert_eq!((m.parts.len(), m.parts[0].name.as_deref(), m.parts[0].instrument), (2, Some("Low"), Instrument::Bass));
        assert_eq!(m.parts[0].notes, [Note { at: 0.0, length: 2.0, key: 40, velocity: 100 }]);
        assert_eq!((m.parts[1].instrument, &m.parts[1].notes[..]), (Instrument::Drums, &[Note { at: 0.0, length: 0.5, key: 36, velocity: 127 }][..]));
        assert!(parse(b"RIFF....").is_err());
        file.truncate(30);
        assert!(parse(&file).is_err(), "nothing in it");
        assert!(is_midi(Path::new("a.MID")) && !is_midi(Path::new("a.wav")));
    }

    #[test]
    fn what_is_written_is_read_again() {
        let note = |at, length, key, velocity| Note { at, length, key, velocity };
        let mut p = Project::default();
        p.tempo = Tempo { bpm: 90.0, beats: 3 };
        p.tempos = vec![TempoChange { bar: 2, tempo: Tempo { bpm: 120.0, beats: 4 } }];
        let [bass, drums, silent] = [Instrument::Bass, Instrument::Drums, Instrument::Lead].map(|i| p.add_instrument(i));
        // Twice: once in each tempo.
        let low = p.add_notes(bass, 0, 3, vec![note(0.0, 1.0, 40, 100), note(2.0, 1.0, 47, 1)]).unwrap();
        p.clip_mut(low).unwrap().trim_end(192_000, u64::MAX);
        let at = p.times().frame(10.0) as u64;
        p.add_notes(drums, at, 4, vec![note(0.5, 0.25, 36, 127)]).unwrap();
        p.add_notes(silent, 0, 4, vec![note(0.0, 1.0, 60, 100)]).unwrap();
        p.tracks[2].mute = true;
        let m = parse(&song_to_midi(&p).unwrap()).unwrap();
        assert!((m.tempo.unwrap().bpm - 90.0).abs() < 1e-3);
        assert!(m.tempos.len() == 1 && m.tempos[0].bar == 2 && m.tempos[0].tempo.beats == 4);
        let words: Vec<String> = m.parts.iter().map(|p| p.notes.iter().map(|n| format!("{}@{:.2}+{:.2}v{}", n.key, n.at, n.length, n.velocity)).collect::<Vec<_>>().join(" ")).collect();
        assert_eq!(words, ["40@0.00+1.00v100 47@2.00+1.00v1 40@3.00+1.00v100 47@5.00+1.00v1", "36@10.50+0.25v127"]);
        for i in Instrument::ALL.into_iter().filter(|i| *i != Instrument::Drums) { assert_eq!(closest(program(i)), i) }
    }
}
