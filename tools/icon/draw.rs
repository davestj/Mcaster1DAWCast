// SPDX-License-Identifier: GPL-3.0-or-later
//! Draws the icon: a solid model, lit by lamps and followed ray by ray. From Mcaster1DNMS, with a model of its own.
//! No library needed; make.sh builds and runs it:
//!   draw SIZE RAYS [1 for small sizes] [width of the tile, of 1024] > icon.pam
use std::io::Write;
use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy)]
struct V(f32, f32, f32);
impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        V(self.0 + o.0, self.1 + o.1, self.2 + o.2)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        V(self.0 - o.0, self.1 - o.1, self.2 - o.2)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        V(self.0 * k, self.1 * k, self.2 * k)
    }
}
impl V {
    fn dot(self, o: V) -> f32 {
        self.0 * o.0 + self.1 * o.1 + self.2 * o.2
    }
    fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    fn unit(self) -> V {
        self * (1.0 / self.length())
    }
    fn tint(self, o: V) -> V {
        V(self.0 * o.0, self.1 * o.1, self.2 * o.2)
    }
    fn mix(self, o: V, k: f32) -> V {
        self * (1.0 - k) + o * k
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stuff {
    Tile,
    Well,
    Gold,
    Blue,
    Green,
    Amber,
    Ink,
    Light,
}

/// For small sizes: fewer and larger parts.
static SMALL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn small() -> bool {
    SMALL.load(std::sync::atomic::Ordering::Relaxed)
}

const FRONT: f32 = 0.14;

fn capsule(p: V, a: V, b: V, r: f32) -> f32 {
    let (pa, ba) = (p - a, b - a);
    let h = (pa.dot(ba) / ba.dot(ba)).clamp(0.0, 1.0);
    (pa - ba * h).length() - r
}

/// The outline of the tile, seen from the front.
fn outline(p: V) -> f32 {
    let r = 0.44;
    let (x, y) = (p.0.abs() - 1.0 + r, p.1.abs() - 1.0 + r);
    let (ax, ay) = (x.max(0.0), y.max(0.0));
    // A little fuller than a circle, as the icons of macOS are.
    (ax.powf(2.5) + ay.powf(2.5)).powf(0.4) + x.max(y).min(0.0) - r
}

/// A box with round edges: half of its size, and how round it is.
fn block(p: V, half: V, round: f32) -> f32 {
    let q = V(p.0.abs() - half.0 + round, p.1.abs() - half.1 + round, p.2.abs() - half.2 + round);
    V(q.0.max(0.0), q.1.max(0.0), q.2.max(0.0)).length() + q.0.max(q.1).max(q.2).min(0.0) - round
}

/// Clips on three tracks: left, right, track, color, and the heights of the wave on it.
type Clip = (f32, f32, f32, Stuff, &'static [f32]);
const CLIPS: [Clip; 4] = [
    (-0.68, 0.12, 0.43, Stuff::Blue, &[0.25, 0.6, 1.0, 0.5, 0.85, 0.35, 0.6]),
    (-0.38, 0.68, 0.0, Stuff::Green, &[0.3, 0.7, 0.45, 1.0, 0.65, 0.9, 0.4, 0.7, 0.25]),
    (-0.68, -0.05, -0.43, Stuff::Amber, &[0.35, 0.9, 0.55, 1.0, 0.3]),
    (0.03, 0.68, -0.43, Stuff::Amber, &[0.3, 0.75, 1.0, 0.5, 0.7]),
];
const CLIPS_SMALL: [Clip; 3] = [
    (-0.74, 0.2, 0.47, Stuff::Blue, &[]),
    (-0.3, 0.74, 0.0, Stuff::Green, &[]),
    (-0.74, 0.5, -0.47, Stuff::Amber, &[]),
];

fn scene(p: V) -> (f32, Stuff) {
    let edge = outline(p);
    let round = 0.07;
    let (dx, dz) = (edge + round, p.2.abs() - FRONT + round);
    let tile = (dx.max(0.0).powi(2) + dz.max(0.0).powi(2)).sqrt() + dx.max(dz).min(0.0) - round;
    // The front is hollow, like the case of a machine.
    let (rim, floor) = (if small() { 0.1 } else { 0.15 }, -0.05);
    let hollow = (edge + rim).max(floor - p.2);
    let mut best = (tile.max(-hollow), Stuff::Tile);
    if p.2 < -0.1 {
        return best;
    }
    let mut put = |d: f32, s: Stuff| {
        if d < best.0 {
            best = (d, s);
        }
    };
    put((edge + rim).max((p.2 - floor - 0.004).abs() - 0.006), Stuff::Well);
    // Gold around the hollow.
    let wire = if small() { 0.035 } else { 0.027 };
    put(((edge + rim).powi(2) + (p.2 - FRONT).powi(2)).sqrt() - wire, Stuff::Gold);

    let (clips, tall): (&[Clip], f32) = if small() { (&CLIPS_SMALL, 0.19) } else { (&CLIPS, 0.175) };
    for &(left, right, y, color, wave) in clips {
        let q = p - V((left + right) / 2.0, y, 0.2);
        // Full like a cushion, so that it shows the lamps.
        let sag = 0.06 * (q.1 / tall).powi(2).min(1.2) + 0.03 * (q.0 * 2.0 / (right - left)).powi(6).min(1.2);
        let d = block(V(q.0, q.1, q.2 + sag), V((right - left) / 2.0, tall, 0.14), 0.085) * 0.85;
        put(d, color);
        // The wave stands out of the clip a little.
        if d > 0.12 {
            put(d - 0.06, color);
            continue;
        }
        let step = (right - left - 0.06) / wave.len().max(1) as f32;
        for (n, h) in wave.iter().enumerate() {
            let x = left + 0.03 + step * (n as f32 + 0.5);
            let h = h * 0.105;
            put(capsule(p, V(x, y - h, 0.325), V(x, y + h, 0.325), 0.029), Stuff::Ink);
        }
    }

    // The playhead: a tube of light with a golden handle.
    let (x, r) = if small() { (0.34, 0.062) } else { (0.29, 0.03) };
    let z = 0.45;
    put(capsule(p, V(x, -0.77, z), V(x, 0.72, z), r), Stuff::Light);
    let y = if small() { 0.74 } else { 0.75 };
    let wide = if small() { 0.17 } else { 0.125 };
    // Square at the top, a point at the bottom.
    let (a, b) = ((p.0 - x).abs(), p.1 - y);
    let round = 0.035;
    let shape = (a - wide + round).max(b - wide * 0.75 + round).max((a - b) * 0.7071 - wide * 0.85 + round);
    let bulge = 2.2 * (a * a + b * b);
    let (dx, dz) = (shape, (p.2 - z).abs() - 0.12 + round + bulge);
    put(((dx.max(0.0).powi(2) + dz.max(0.0).powi(2)).sqrt() + dx.max(dz).min(0.0) - round) * 0.8, Stuff::Gold);
    best
}

fn normal(p: V) -> V {
    let e = 0.0008;
    let mut n = V(0.0, 0.0, 0.0);
    for k in [V(1.0, -1.0, -1.0), V(-1.0, -1.0, 1.0), V(-1.0, 1.0, -1.0), V(1.0, 1.0, 1.0)] {
        n = n + k * scene(p + k * e).0;
    }
    n.unit()
}

/// A room with one large lamp above on the left, a narrow one on the right, and a warm floor.
fn room(d: V) -> V {
    let mut light = V(0.24, 0.24, 0.29).mix(V(0.62, 0.68, 0.82), d.1 * 0.5 + 0.5);
    let lamp = |to: V, wide: f32, soft: f32| {
        let k = ((d.dot(to.unit()) - wide) / soft).clamp(0.0, 1.0);
        k * k * (3.0 - 2.0 * k)
    };
    light = light + V(1.0, 0.98, 0.94) * (6.5 * lamp(V(-0.45, 0.75, 0.95), 0.84, 0.1));
    light = light + V(0.75, 0.88, 1.0) * (3.0 * lamp(V(0.95, 0.15, 0.5), 0.93, 0.04));
    light + V(1.0, 0.7, 0.35) * (0.55 * lamp(V(0.1, -1.0, 0.5), 0.6, 0.3))
}

struct Dice(u64);
impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }
    fn ball(&mut self) -> V {
        let z = self.roll() * 2.0 - 1.0;
        let a = self.roll() * std::f32::consts::TAU;
        let r = (1.0 - z * z).max(0.0).sqrt();
        V(r * a.cos(), r * a.sin(), z)
    }
}

fn hit(from: V, d: V) -> Option<(V, Stuff)> {
    let mut t = 0.0;
    for _ in 0..160 {
        let p = from + d * t;
        let (near, stuff) = scene(p);
        if near < 0.0004 {
            return Some((p, stuff));
        }
        t += near * 0.9;
        if t > 9.0 || (p.2 > 0.75 && d.2 > 0.0) || (p.2 < -0.5 && d.2 < 0.0) {
            return None;
        }
    }
    None
}

/// The light that comes along a ray, or nothing if there is only the room.
fn follow(mut from: V, mut d: V, dice: &mut Dice) -> Option<V> {
    let mut left = V(1.0, 1.0, 1.0);
    let mut first = true;
    for _ in 0..5 {
        let Some((p, stuff)) = hit(from, d) else {
            return if first { None } else { Some(left.tint(room(d))) };
        };
        let n = normal(p);
        let facing = (-d.dot(n)).clamp(0.0, 1.0);
        let grazing = (1.0 - facing).powi(5);
        let mirror = d + n * (2.0 * facing);
        let (shine, rough, color) = match stuff {
            Stuff::Gold => (0.72, 0.2, V(1.0, 0.5, 0.05).mix(V(1.0, 0.92, 0.75), grazing)),
            Stuff::Tile => {
                let k = ((p.1 - p.0 * 0.45) * 0.4 + 0.5).clamp(0.0, 1.0);
                (0.05 + 0.95 * grazing, 0.07, V(0.004, 0.016, 0.075).mix(V(0.008, 0.125, 0.5), k))
            }
            Stuff::Well => (0.05 + 0.6 * grazing, 0.12, V(0.003, 0.013, 0.05)),
            Stuff::Blue => (0.07 + 0.93 * grazing, 0.05, V(0.002, 0.3, 0.86)),
            Stuff::Green => (0.07 + 0.93 * grazing, 0.05, V(0.003, 0.33, 0.035)),
            Stuff::Amber => (0.07 + 0.93 * grazing, 0.05, V(0.95, 0.3, 0.002)),
            Stuff::Ink => (0.1 + 0.9 * grazing, 0.06, V(0.004, 0.018, 0.07)),
            Stuff::Light => return Some(left.tint(if first { V(0.95, 1.7, 1.9) } else { V(2.4, 5.0, 6.5) })),
        };
        first = false;
        let shiny = dice.roll() < shine;
        if shiny {
            d = (mirror + dice.ball() * (rough * dice.roll().sqrt())).unit();
            if stuff == Stuff::Gold {
                left = left.tint(color);
            }
        } else {
            d = (n + dice.ball() * 0.999).unit();
            left = left.tint(color);
        }
        if d.dot(n) <= 0.0 {
            d = d - n * (2.0 * d.dot(n));
        }
        from = p + n * 0.0015;
    }
    Some(left * 0.1)
}

/// Bright parts become white softly, and not at once.
fn film(x: f32) -> f32 {
    let x = x * 0.95;
    let y = (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
    y.clamp(0.0, 1.0).powf(1.0 / 2.2)
}

fn main() {
    let mut given = std::env::args().skip(1).map(|a| a.parse::<usize>().unwrap_or(64));
    let (size, rays) = (given.next().unwrap_or(256), given.next().unwrap_or(64));
    SMALL.store(given.next() == Some(1), std::sync::atomic::Ordering::Relaxed);
    // How much of 1024 the tile takes: 824 as Apple wants it, more on other systems.
    let tile = given.next().unwrap_or(824) as f32;
    let threads = std::thread::available_parallelism().map_or(4, |n| (n.get() / 2).max(1));
    let mut picture = vec![0u8; size * size * 4];
    let line = |y: usize, row: &mut [u8]| {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15 ^ ((y as u64 + 1) * 0x1234_5678_9abc_def1));
        for (x, out) in row.chunks_exact_mut(4).enumerate() {
            let (mut sum, mut hits) = (V(0.0, 0.0, 0.0), 0.0);
            for _ in 0..rays {
                let scale = 2.0 * 1024.0 / tile / size as f32;
                let at = |i: usize, r: f32| (i as f32 + r - size as f32 / 2.0) * scale;
                let to = V(at(x, dice.roll()), -at(y, dice.roll()), FRONT);
                let eye = V(0.0, 0.0, 7.0);
                if let Some(light) = follow(eye, (to - eye).unit(), &mut dice) {
                    // Without rare very bright rays, which would stay as dots.
                    sum = sum + V(light.0.min(5.0), light.1.min(5.0), light.2.min(5.0));
                    hits += 1.0;
                }
            }
            if hits > 0.0 {
                let c = sum * (1.0 / hits);
                for (o, v) in out.iter_mut().zip([film(c.0), film(c.1), film(c.2), hits / rays as f32]) {
                    *o = (v * 255.0 + 0.5) as u8;
                }
            }
        }
    };
    let rows: Vec<_> = picture.chunks_exact_mut(size * 4).enumerate().collect();
    let rows = std::sync::Mutex::new(rows);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let next = rows.lock().ok().and_then(|mut r| r.pop());
                let Some((y, row)) = next else { break };
                line(y, row);
            });
        }
    });
    let head = format!("P7\nWIDTH {size}\nHEIGHT {size}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n");
    let mut out = std::io::stdout().lock();
    if out.write_all(head.as_bytes()).and_then(|()| out.write_all(&picture)).is_err() {
        std::process::exit(1);
    }
}
