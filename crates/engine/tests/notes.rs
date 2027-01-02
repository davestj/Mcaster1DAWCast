// SPDX-License-Identifier: GPL-3.0-or-later
//! Notes in the finished mix.

use dawcast_core::{Instrument, Note, Project, Tempo, TempoChange};
use dawcast_engine::{Desk, Rack, Sounds};

#[test]
fn notes_are_heard_on_their_beats_in_every_tempo() {
    let mut p = Project::default();
    let t = p.add_instrument(Instrument::Drums);
    let id = p.add_notes(t, 0, 1, vec![Note { at: 0.0, length: 0.25, key: 37, velocity: 120 }]).unwrap();
    p.tempos = vec![TempoChange { bar: 2, tempo: Tempo { bpm: 77.7, beats: 3 } }, TempoChange { bar: 5, tempo: Tempo { bpm: 181.0, beats: 4 } }];
    p.clip_mut(id).unwrap().length = 30 * 48_000;
    for block in [512usize, 333] {
        let mut desk = Desk::new(&p, &Rack::new()).unwrap();
        let mut out = vec![0.0; p.finish() as usize * 2];
        out.chunks_mut(block * 2).enumerate().for_each(|(n, b)| desk.run(&p, &Sounds::new(), (n * block) as u64, b).unwrap());
        let loud: Vec<bool> = out.as_chunks::<2>().0.iter().map(|f| f[0].abs() > 0.02).collect();
        let times = p.times();
        let beats = times.beat(30.0 * 48_000.0).floor() as usize;
        assert!(beats > 60);
        for n in 0..beats {
            let due = times.frame(n as f64) as usize;
            assert!(loud[due..due + 40].contains(&true) && !loud[due.saturating_sub(2_000)..due].contains(&true), "beat {n}");
        }
    }
}
