// SPDX-License-Identifier: GPL-3.0-or-later
//! Lines of points along the song that faders, knobs and effects follow.

use serde::{Deserialize, Serialize};

use crate::{MASTER, Project};

/// Something that can move. Strips are ids of tracks or buses, or `MASTER`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Control {
    /// In decibels.
    Volume(u64),
    /// From -1 to 1.
    Pan(u64),
    /// Of a track to a bus, in decibels.
    Send(u64, u64),
    /// Of a plugin by its insert and its own number for it. From 0 to 1, as its knob turns.
    Param(u64, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub at: u64,
    pub value: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub control: Control,
    /// In order, at least one, never two at the same place.
    pub points: Vec<Point>,
}

/// Frames in which a control glides back to its line after it was moved by hand.
pub const GLIDE: u64 = 4_800;

impl Lane {
    /// Straight between points, level before the first and after the last.
    pub fn value(&self, at: u64) -> f32 {
        let next = self.points.partition_point(|p| p.at <= at);
        match (next.checked_sub(1).and_then(|i| self.points.get(i)), self.points.get(next)) {
            (Some(a), Some(b)) => a.value + (b.value - a.value) * ((at - a.at) as f64 / (b.at - a.at) as f64) as f32,
            (Some(p), None) | (None, Some(p)) => p.value,
            (None, None) => 0.0,
        }
    }

    /// Its index.
    pub fn put(&mut self, at: u64, value: f32) -> usize {
        let i = self.points.partition_point(|p| p.at < at);
        match self.points.get_mut(i).filter(|p| p.at == at) {
            Some(p) => p.value = value,
            None => self.points.insert(i, Point { at, value }),
        }
        i
    }
}

/// Leaves out points that lie closer to the line between the others than `near`.
pub fn thin(points: &[Point], near: f32) -> Vec<Point> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return Vec::new() };
    let mut keep = vec![false; points.len()];
    (keep[0], keep[points.len() - 1]) = (true, true);
    let mut parts = vec![(0, points.len() - 1)];
    while let Some((a, b)) = parts.pop() {
        let line = Lane { control: Control::Volume(MASTER), points: vec![points[a], points[b]] };
        let off = |i: usize| (points[i].value - line.value(points[i].at)).abs();
        if let Some(i) = (a + 1..b).max_by(|x, y| off(*x).total_cmp(&off(*y))).filter(|i| off(*i) > near) {
            keep[i] = true;
            parts.extend([(a, i), (i, b)]);
        }
    }
    if first.at == last.at { return vec![*last] }
    points.iter().zip(keep).filter(|k| k.1).map(|k| *k.0).collect()
}

impl Project {
    pub fn lane(&self, control: Control) -> Option<&Lane> {
        self.automation.iter().find(|l| l.control == control)
    }

    pub fn lane_mut(&mut self, control: Control) -> Option<&mut Lane> {
        self.automation.iter_mut().find(|l| l.control == control)
    }

    /// A new point, and a new line if there was none. Its index.
    pub fn put_point(&mut self, control: Control, at: u64, value: f32) -> usize {
        match self.lane_mut(control) {
            Some(l) => l.put(at, value),
            None => {
                self.automation.push(Lane { control, points: vec![Point { at, value }] });
                0
            }
        }
    }

    /// The line goes with its last point.
    pub fn remove_point(&mut self, control: Control, index: usize) {
        if let Some(l) = self.lane_mut(control).filter(|l| index < l.points.len()) {
            l.points.remove(index);
        }
        self.automation.retain(|l| !l.points.is_empty());
    }

    pub fn clear_lane(&mut self, control: Control) {
        self.automation.retain(|l| l.control != control);
    }

    /// What a hand did, over what was there. `still` is where the control stood if it had no line. After it the control
    /// glides back to its line, or stays if nothing comes any more.
    pub fn write_moves(&mut self, control: Control, moves: &[Point], still: f32) {
        let (Some(first), Some(last)) = (moves.first().copied(), moves.last().copied()) else { return };
        if self.lane(control).is_none() && first.at > 0 {
            self.put_point(control, 0, still);
        }
        let old = self.lane(control).cloned();
        let lane = match self.automation.iter().position(|l| l.control == control) {
            Some(i) => &mut self.automation[i],
            None => {
                self.automation.push(Lane { control, points: moves.to_vec() });
                return;
            }
        };
        let back = last.at + GLIDE;
        let goes_on = lane.points.last().is_some_and(|p| p.at > last.at);
        lane.points.retain(|p| p.at < first.at || p.at > if goes_on { back } else { last.at });
        if let Some(old) = old {
            if first.at > 0 { lane.put(first.at - 1, old.value(first.at - 1)); }
            if goes_on { lane.put(back, old.value(back)); }
        }
        for p in moves { lane.put(p.at, p.value); }
    }

    /// Takes away the lines of everything that is gone.
    pub(crate) fn tidy(&mut self) {
        let mut lanes = std::mem::take(&mut self.automation);
        lanes.retain(|l| match l.control {
            Control::Volume(s) | Control::Pan(s) => self.chain(s).is_some(),
            Control::Send(t, b) => self.tracks.iter().any(|x| x.id == t) && self.buses.iter().any(|x| x.id == b),
            Control::Param(i, _) => self.inserts().any(|x| x.id == i),
        });
        self.automation = lanes;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PluginFormat;

    fn points(all: &[(u64, f32)]) -> Vec<Point> {
        all.iter().map(|(at, value)| Point { at: *at, value: *value }).collect()
    }

    #[test]
    fn a_line_is_straight_between_its_points() {
        let mut l = Lane { control: Control::Volume(1), points: points(&[(100, 0.0), (200, -10.0)]) };
        assert_eq!([0, 100, 150, 200, 999].map(|at| l.value(at)), [0.0, 0.0, -5.0, -10.0, -10.0]);
        assert_eq!((l.put(150, 3.0), l.put(150, 4.0), l.points.len()), (1, 1, 3));
        assert_eq!((l.value(125), l.value(175)), (2.0, -3.0));
    }

    #[test]
    fn a_hand_writes_over_a_line_and_lets_go() {
        let c = Control::Volume(MASTER);
        let mut p = Project::default();
        // No line yet: still before, and it stays where it was left.
        p.write_moves(c, &points(&[(1_000, 0.0), (2_000, -6.0)]), 2.0);
        let v = |p: &Project, at| p.lane(c).unwrap().value(at);
        assert_eq!([0, 999, 1_000, 2_000, 90_000].map(|at| v(&p, at)), [2.0, 2.0, 0.0, -6.0, -6.0]);
        // In the middle of one: what was before and after is as it was.
        p.put_point(c, 50_000, -20.0);
        let before = [500, 1_500, 9_999, 14_000 + GLIDE, 40_000, 60_000].map(|at| v(&p, at));
        p.write_moves(c, &points(&[(10_000, 5.0), (12_000, 8.0), (14_000, 5.0)]), 0.0);
        let after = [500, 1_500, 9_999, 14_000 + GLIDE, 40_000, 60_000].map(|at| v(&p, at));
        assert!(before.iter().zip(after).all(|(a, b)| (a - b).abs() < 1e-3), "{before:?} {after:?}");
        assert_eq!((v(&p, 12_000), v(&p, 13_000)), (8.0, 6.5));
        assert!(p.lane(c).unwrap().points.windows(2).all(|w| w[0].at < w[1].at));
    }

    #[test]
    fn thinning_keeps_the_shape() {
        let all: Vec<Point> = (0..1_000).map(|i| Point { at: i * 800, value: if i < 500 { i as f32 * 0.02 } else { 10.0 } }).collect();
        let few = thin(&all, 0.05);
        assert!(few.len() <= 4, "{}", few.len());
        let l = Lane { control: Control::Volume(1), points: few };
        assert!(all.iter().all(|p| (l.value(p.at) - p.value).abs() <= 0.06));
        assert_eq!(thin(&points(&[(5, 1.0), (5, 2.0)]), 0.1), points(&[(5, 2.0)]));
    }

    #[test]
    fn lines_go_with_what_they_move_and_are_saved() {
        let mut p = Project::default();
        let clip = p.add_file(std::path::Path::new("a.wav"), 1_000, 0);
        let (track, bus) = (p.tracks[0].id, p.add_bus());
        let eq = p.add_plugin(track, PluginFormat::Mc1, "mc1.eq.parametric10", "EQ").unwrap();
        for c in [Control::Volume(track), Control::Pan(bus), Control::Send(track, bus), Control::Param(eq, 3), Control::Volume(MASTER)] {
            p.put_point(c, 10, 0.5);
        }
        let file = std::env::temp_dir().join(format!("dawcast-lines-{}.dawcast", std::process::id()));
        p.save(&file).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let q = Project::load(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(text.contains("\"version\": 4") && p == q);
        p.remove_plugin(eq);
        assert_eq!(p.automation.len(), 4);
        p.remove_bus(bus);
        assert_eq!(p.automation.len(), 2);
        p.remove_clip(clip);
        assert_eq!(p.automation.iter().map(|l| l.control).collect::<Vec<_>>(), [Control::Volume(MASTER)]);
        p.remove_point(Control::Volume(MASTER), 0);
        assert!(p.automation.is_empty());
    }
}
