// SPDX-License-Identifier: GPL-3.0-or-later

use std::f64::consts::PI;

use codec::{Error, Packet, Settings, Sink, error};

use crate::bits::{Writer, crc8, crc16};

pub const BLOCK: usize = 4096;
/// Bits for each coefficient of the predictor.
const PRECISION: u32 = 14;

/// How hard to look for the smallest result, by quality 0 to 8.
#[derive(Clone, Copy)]
struct Effort {
    order: usize,
    partitions: u32,
    /// Predictor orders to try in full, besides the one that looks best.
    tries: usize,
    windows: usize,
}

fn effort(quality: u8) -> Effort {
    let (order, partitions, tries, windows) = match quality {
        0 => (0, 3, 0, 0),
        1 | 2 => (6, 4, 0, 1),
        3..=5 => (8, 5, 0, 1),
        6 | 7 => (12, 6, 1, 2),
        _ => (12, 6, 3, 3),
    };
    Effort {
        order,
        partitions,
        tries,
        windows,
    }
}

pub struct Encoder {
    sample_rate: u32,
    channels: usize,
    bits: u32,
    effort: Effort,
    windows: Vec<Vec<f64>>,
    headers: Vec<Vec<u8>>,
    waiting: Vec<i32>,
    frame: u32,
}

impl Encoder {
    /// `bits` is 16 or 24 for each sample.
    pub fn new(settings: &Settings, bits: u32, tags: &[(String, String)]) -> Result<Self, Error> {
        if !matches!(settings.channels, 1 | 2) || !matches!(bits, 16 | 24) || settings.quality > 8 {
            return error("FLAC: takes 1 or 2 channels, 16 or 24 bits, and quality 0 to 8");
        }
        if !(1..=655_350).contains(&settings.sample_rate) {
            return error("FLAC: sample rate out of range");
        }
        let effort = effort(settings.quality);
        let windows = [0.5, 0.1, 1.0][..effort.windows]
            .iter()
            .map(|taper| tukey(BLOCK, *taper))
            .collect();
        let mut encoder = Self {
            sample_rate: settings.sample_rate,
            channels: settings.channels.into(),
            bits,
            effort,
            windows,
            headers: Vec::new(),
            waiting: Vec::new(),
            frame: 0,
        };
        let comments = codec::comments(tags);
        let mut block = vec![0x84];
        block.extend(&(comments.len() as u32).to_be_bytes()[1..]);
        block.extend(comments);
        encoder.headers = vec![encoder.stream_info(), block];
        Ok(encoder)
    }

    /// The first metadata block. Length and checksum of the whole are not known
    /// in a live stream, which the format allows.
    fn stream_info(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.put(0, 8);
        w.put(34, 24);
        w.put(BLOCK as u32, 16);
        w.put(BLOCK as u32, 16);
        w.put(0, 24);
        w.put(0, 24);
        w.put(self.sample_rate, 20);
        w.put(self.channels as u32 - 1, 3);
        w.put(self.bits - 1, 5);
        w.put(0, 32);
        w.put(0, 4);
        let mut bytes = w.bytes;
        bytes.resize(4 + 34, 0);
        bytes
    }

    /// The metadata blocks: STREAMINFO and VORBIS_COMMENT.
    pub fn metadata(&self) -> &[Vec<u8>] {
        &self.headers
    }

    pub fn encode(&mut self, pcm: &[i32], sink: Sink<'_>) {
        self.waiting.extend(pcm);
        let size = BLOCK * self.channels;
        let mut waiting = std::mem::take(&mut self.waiting);
        let whole = waiting.len() / size * size;
        for block in waiting[..whole].chunks_exact(size) {
            self.block(block, sink);
        }
        waiting.drain(..whole);
        self.waiting = waiting;
    }

    pub fn finish(&mut self, sink: Sink<'_>) {
        let rest = std::mem::take(&mut self.waiting);
        if rest.len() >= self.channels {
            self.block(&rest, sink);
        }
    }

    fn block(&mut self, pcm: &[i32], sink: Sink<'_>) {
        let samples = pcm.len() / self.channels;
        let channel =
            |c: usize| -> Vec<i32> { pcm.iter().skip(c).step_by(self.channels).copied().collect() };
        let mut w = Writer::default();
        let left = channel(0);
        if self.channels == 1 {
            let only = self.plan(&left, self.bits);
            self.header(&mut w, samples, 0);
            only.write(&mut w, &left);
        } else {
            let right = channel(1);
            let pairs = || left.iter().zip(&right);
            let middle: Vec<i32> = pairs().map(|(l, r)| (l + r) >> 1).collect();
            let side: Vec<i32> = pairs().map(|(l, r)| l - r).collect();
            let l = self.plan(&left, self.bits);
            let r = self.plan(&right, self.bits);
            let m = self.plan(&middle, self.bits);
            let s = self.plan(&side, self.bits + 1);
            let ways = [
                (1, (&l, &left), (&r, &right)),
                (8, (&l, &left), (&s, &side)),
                (9, (&s, &side), (&r, &right)),
                (10, (&m, &middle), (&s, &side)),
            ];
            if let Some((code, a, b)) = ways.into_iter().min_by_key(|(_, a, b)| a.0.cost + b.0.cost)
            {
                self.header(&mut w, samples, code);
                a.0.write(&mut w, a.1);
                b.0.write(&mut w, b.1);
            }
        }
        w.align();
        let crc = crc16(&w.bytes);
        w.put(crc.into(), 16);
        self.frame = (self.frame + 1) & 0x7fff_ffff;
        sink(Packet {
            data: &w.bytes,
            samples: samples as u32,
        });
    }

    fn header(&self, w: &mut Writer, samples: usize, channels: u32) {
        w.put(0xfff8, 16);
        w.put(if samples == BLOCK { 12 } else { 7 }, 4);
        w.put(
            match self.sample_rate {
                88_200 => 1,
                22_050 => 6,
                32_000 => 8,
                44_100 => 9,
                48_000 => 10,
                96_000 => 11,
                _ => 0,
            },
            4,
        );
        w.put(channels, 4);
        w.put(if self.bits == 16 { 4 } else { 6 }, 3);
        w.put(0, 1);
        // The frame number, in the way of UTF-8 but up to 31 bits.
        let n = self.frame;
        if n < 0x80 {
            w.put(n, 8);
        } else {
            let more = (2..=6).find(|m| n < 1 << (5 * m + 1)).unwrap_or(6);
            w.put((0xff00 >> more) & 0xff | n >> (6 * (more - 1)), 8);
            for i in (0..more - 1).rev() {
                w.put(0x80 | n >> (6 * i) & 0x3f, 8);
            }
        }
        if samples != BLOCK {
            w.put(samples as u32 - 1, 16);
        }
        w.put(crc8(&w.bytes).into(), 8);
    }

    /// Finds the smallest way to write one channel.
    fn plan(&self, pcm: &[i32], bits: u32) -> Plan {
        // 16-bit sound in 24 bits has 8 zeros in each sample. They cost nothing
        // if they are named once.
        let wasted = pcm.iter().fold(0, |all, s| all | s).trailing_zeros();
        if wasted == 0 || wasted >= bits {
            return self.plan_exact(pcm, bits);
        }
        let pcm: Vec<i32> = pcm.iter().map(|s| s >> wasted).collect();
        let plan = self.plan_exact(&pcm, bits - wasted);
        Plan {
            cost: plan.cost + u64::from(wasted),
            wasted,
            ..plan
        }
    }

    fn plan_exact(&self, pcm: &[i32], bits: u32) -> Plan {
        if pcm.iter().all(|s| *s == pcm[0]) {
            return Plan {
                bits,
                wasted: 0,
                cost: 8 + u64::from(bits),
                kind: Kind::Constant,
            };
        }
        let mut best = Plan {
            bits,
            wasted: 0,
            cost: 8 + pcm.len() as u64 * u64::from(bits),
            kind: Kind::Verbatim,
        };
        let mut offer =
            |order: usize, extra: u64, residual: Vec<i32>, predictor: Option<Predictor>| {
                let rice = Rice::plan(&residual, order, pcm.len(), self.effort.partitions);
                let cost = 8 + order as u64 * u64::from(bits) + extra + rice.cost;
                if cost < best.cost {
                    let kind = Kind::Predicted {
                        order,
                        predictor,
                        residual,
                        rice,
                    };
                    best = Plan {
                        bits,
                        wasted: 0,
                        cost,
                        kind,
                    };
                }
            };

        let fixed = (0..=4.min(pcm.len() - 1)).filter_map(|order| {
            let residual = fixed_residual(pcm, order)?;
            let size: u64 = residual.iter().map(|r| u64::from(r.unsigned_abs())).sum();
            Some((size, order, residual))
        });
        if let Some((_, order, residual)) = fixed.min_by_key(|(size, ..)| *size) {
            offer(order, 0, residual, None);
        }

        let most = self.effort.order.min(pcm.len() - 1);
        if most > 0 {
            let short: Vec<Vec<f64>>;
            let windows = if pcm.len() == BLOCK {
                &self.windows
            } else {
                short = vec![tukey(pcm.len(), 0.5)];
                &short
            };
            for window in windows {
                for (order, coefficients) in self.predictors(pcm, bits, window, most) {
                    if let Some(p) = Predictor::new(&coefficients)
                        && let Some(residual) = p.residual(pcm)
                    {
                        let extra = 4 + 5 + order as u64 * u64::from(PRECISION);
                        offer(order, extra, residual, Some(p));
                    }
                }
            }
        }
        best
    }

    /// The orders that promise the smallest result, with their coefficients.
    fn predictors(
        &self,
        pcm: &[i32],
        bits: u32,
        window: &[f64],
        most: usize,
    ) -> Vec<(usize, Vec<f64>)> {
        let shaped: Vec<f64> = pcm
            .iter()
            .zip(window)
            .map(|(s, w)| f64::from(*s) * w)
            .collect();
        let correlation: Vec<f64> = (0..=most)
            .map(|lag| shaped[lag..].iter().zip(&shaped).map(|(a, b)| a * b).sum())
            .collect();
        let n = pcm.len() as f64;
        let mut found: Vec<(f64, usize, Vec<f64>)> = levinson(&correlation)
            .into_iter()
            .enumerate()
            .map(|(i, (energy, coefficients))| {
                let order = i + 1;
                let each = (0.5 * (energy * 0.5 / n).max(1e-9).log2()).max(0.0);
                let cost = each * (n - order as f64) + order as f64 * f64::from(bits + PRECISION);
                (cost, order, coefficients)
            })
            .collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.truncate(1 + self.effort.tries);
        found.into_iter().map(|(_, order, c)| (order, c)).collect()
    }
}

fn tukey(size: usize, taper: f64) -> Vec<f64> {
    let edge = taper * size as f64 / 2.0;
    (0..size)
        .map(|i| {
            let from_end = i.min(size - 1 - i) as f64 + 0.5;
            if from_end < edge {
                0.5 - 0.5 * (PI * from_end / edge).cos()
            } else {
                1.0
            }
        })
        .collect()
}

/// The error that is left and the coefficients, for each order from 1.
fn levinson(correlation: &[f64]) -> Vec<(f64, Vec<f64>)> {
    let mut energy = correlation[0];
    let mut c: Vec<f64> = Vec::new();
    let mut found = Vec::new();
    for order in 1..correlation.len() {
        if energy <= 0.0 {
            break;
        }
        let sum: f64 = c
            .iter()
            .enumerate()
            .map(|(j, v)| v * correlation[order - 1 - j])
            .sum();
        let reflection = (correlation[order] - sum) / energy;
        let old = c.clone();
        for (v, o) in c.iter_mut().zip(old.iter().rev()) {
            *v -= reflection * o;
        }
        c.push(reflection);
        energy *= 1.0 - reflection * reflection;
        found.push((energy, c.clone()));
    }
    found
}

/// `None` if a value does not fit.
fn fixed_residual(pcm: &[i32], order: usize) -> Option<Vec<i32>> {
    let factors: &[i64] = [&[][..], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]][order];
    residual(pcm, factors, 0)
}

fn residual(pcm: &[i32], factors: &[i64], shift: u32) -> Option<Vec<i32>> {
    (factors.len()..pcm.len())
        .map(|i| {
            let before = pcm[i - factors.len()..i].iter().rev();
            let sum: i64 = before.zip(factors).map(|(s, f)| i64::from(*s) * f).sum();
            i32::try_from(i64::from(pcm[i]) - (sum >> shift))
                .ok()
                .filter(|r| *r != i32::MIN)
        })
        .collect()
}

struct Predictor {
    factors: Vec<i64>,
    shift: u32,
}

impl Predictor {
    fn new(coefficients: &[f64]) -> Option<Self> {
        let largest = coefficients.iter().fold(0.0f64, |m, c| m.max(c.abs()));
        if largest <= 0.0 || !largest.is_finite() {
            return None;
        }
        let limit = f64::from(1 << (PRECISION - 1));
        let shift = ((limit - 1.0) / largest).log2().floor();
        if shift < 0.0 {
            return None;
        }
        let shift = shift.min(15.0) as u32;
        // What rounding loses is carried on to the next one.
        let mut carry = 0.0;
        let factors = coefficients
            .iter()
            .map(|c| {
                let exact = c * f64::from(1 << shift) + carry;
                let rounded = exact.round().clamp(-limit, limit - 1.0);
                carry = exact - rounded;
                rounded as i64
            })
            .collect();
        Some(Self { factors, shift })
    }

    fn residual(&self, pcm: &[i32]) -> Option<Vec<i32>> {
        residual(pcm, &self.factors, self.shift)
    }
}

enum Kind {
    Constant,
    Verbatim,
    Predicted {
        order: usize,
        /// `None` for the fixed predictors of the format.
        predictor: Option<Predictor>,
        residual: Vec<i32>,
        rice: Rice,
    },
}

struct Plan {
    /// Of each sample, without the wasted ones.
    bits: u32,
    /// Zeros at the end of every sample.
    wasted: u32,
    cost: u64,
    kind: Kind,
}

impl Plan {
    fn head(&self, w: &mut Writer, kind: u32) {
        w.put(kind << 1 | u32::from(self.wasted > 0), 8);
        if self.wasted > 0 {
            w.unary(self.wasted - 1);
        }
    }

    fn write(&self, w: &mut Writer, pcm: &[i32]) {
        let sample = |w: &mut Writer, s: i32| w.signed(s >> self.wasted, self.bits);
        match &self.kind {
            Kind::Constant => {
                self.head(w, 0);
                sample(w, pcm[0]);
            }
            Kind::Verbatim => {
                self.head(w, 1);
                for s in pcm {
                    sample(w, *s);
                }
            }
            Kind::Predicted {
                order,
                predictor,
                residual,
                rice,
            } => {
                let kind = match predictor {
                    None => 8 + *order as u32,
                    Some(_) => 32 + *order as u32 - 1,
                };
                self.head(w, kind);
                for s in &pcm[..*order] {
                    sample(w, *s);
                }
                if let Some(p) = predictor {
                    w.put(PRECISION - 1, 4);
                    w.put(p.shift, 5);
                    for f in &p.factors {
                        w.signed(*f as i32, PRECISION);
                    }
                }
                rice.write(w, residual, *order, pcm.len());
            }
        }
    }
}

fn fold(value: i32) -> u32 {
    (value << 1 ^ value >> 31) as u32
}

/// How the residual is split, and the Rice parameter of each part.
struct Rice {
    order: u32,
    parameters: Vec<u8>,
    cost: u64,
}

/// Parameters 0 to 14 fit the short form of the format.
const SHORT: usize = 15;
const LONG: usize = 31;

impl Rice {
    fn plan(residual: &[i32], order: usize, size: usize, most: u32) -> Self {
        let most = (0..=most)
            .rev()
            .find(|p| size.is_multiple_of(1 << p) && size >> p > order)
            .unwrap_or(0);
        // The exact cost with every parameter for the smallest parts. Larger
        // parts are sums of these.
        let mut costs: Vec<[u64; LONG]> = Vec::new();
        let mut rest = residual;
        for part in 0..1 << most {
            let count = (size >> most) - if part == 0 { order } else { 0 };
            let (now, later) = rest.split_at(count);
            rest = later;
            let mut cost = [0; LONG];
            for (k, cost) in cost.iter_mut().enumerate() {
                let quotients: u64 = now.iter().map(|r| u64::from(fold(*r) >> k)).sum();
                *cost = quotients + count as u64 * (k as u64 + 1);
            }
            costs.push(cost);
        }
        let mut best: Option<Self> = None;
        for order in (0..=most).rev() {
            for (limit, width) in [(SHORT, 4), (LONG, 5)] {
                let mut parameters = Vec::with_capacity(costs.len());
                let mut cost = 6 + (width * costs.len()) as u64;
                for part in &costs {
                    let choice = part[..limit].iter().enumerate().min_by_key(|(_, c)| **c);
                    let (k, c) = choice.map_or((0, 0), |(k, c)| (k, *c));
                    parameters.push(k as u8);
                    cost += c;
                }
                if best.as_ref().is_none_or(|b| cost < b.cost) {
                    best = Some(Self {
                        order,
                        parameters,
                        cost,
                    });
                }
            }
            costs = costs
                .chunks(2)
                .map(|pair| std::array::from_fn(|k| pair.iter().map(|c| c[k]).sum()))
                .collect();
        }
        best.unwrap_or(Self {
            order: 0,
            parameters: vec![0],
            cost: u64::MAX / 4,
        })
    }

    fn write(&self, w: &mut Writer, residual: &[i32], order: usize, size: usize) {
        let long = self.parameters.iter().any(|k| *k as usize >= SHORT);
        w.put(long.into(), 2);
        w.put(self.order, 4);
        let mut rest = residual;
        for (part, k) in self.parameters.iter().enumerate() {
            let k = u32::from(*k);
            w.put(k, if long { 5 } else { 4 });
            let count = (size >> self.order) - if part == 0 { order } else { 0 };
            let (now, later) = rest.split_at(count);
            rest = later;
            for r in now {
                let value = fold(*r);
                w.unary(value >> k);
                w.put(value, k);
            }
        }
    }
}
