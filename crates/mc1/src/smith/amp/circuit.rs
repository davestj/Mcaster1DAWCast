// SPDX-License-Identifier: GPL-3.0-or-later
//! Solves a circuit moment by moment.
//!
//! Resistors, capacitors and coils follow the trapezoidal rule, so what is linear comes down to a few sums worked
//! out beforehand. Tubes and diodes are then found by Newton's method at every step.

use super::tube::{self, Pentode, Triode};

/// A point in the circuit. `GROUND` is 0 volts.
pub type Node = usize;
pub const GROUND: Node = 0;

/// Newton's method squares what is left at each try, so after a step this small, as a share of `stride`, the
/// answer is good to microvolts.
const NEAR: f64 = 4e-5;

type Slopes = [[f64; 4]; 4];

#[derive(Clone, Copy, Debug)]
enum Device {
    /// Plate, grid, cathode.
    Triode(Triode, [Node; 3]),
    /// The same, and the screen's steady voltage.
    Pentode(Pentode, [Node; 3], f64),
    /// Two pentodes at the ends of an ideal transformer with a centre tap, and their screens' share of the supply.
    /// Ports: across the whole primary, both grids, and the supply.
    PushPull(Pentode, f64, [Node; 4]),
    /// Two diodes head to tail: leakage in amps, and the voltage that sets how sharply they bend.
    Diodes(f64, f64, [Node; 2]),
}

impl Device {
    fn ports(&self) -> Vec<(Node, Node)> {
        match *self {
            Self::Triode(_, [p, g, k]) | Self::Pentode(_, [p, g, k], _) => vec![(p, k), (g, k)],
            Self::PushPull(_, _, [load, a, b, supply]) => {
                [load, a, b, supply].map(|n| (n, GROUND)).to_vec()
            }
            Self::Diodes(_, _, [a, b]) => vec![(a, b)],
        }
    }

    /// Currents into the ports, and their slopes by row.
    fn currents(&self, v: &[f64], i: &mut [f64], slopes: &mut Slopes) {
        match self {
            Self::Triode(t, _) => {
                let (plate, by_plate, by_grid) = t.plate(v[0], v[1]);
                let (grid, slope) = tube::grid(v[1], t.grid);
                (i[0], i[1]) = (plate, grid);
                (slopes[0][0], slopes[0][1]) = (by_plate, by_grid);
                (slopes[1][0], slopes[1][1]) = (0.0, slope);
            }
            Self::Pentode(t, _, screen) => {
                let (plate, by_plate, by_grid) = t.plate(v[0], v[1], *screen);
                let (grid, slope) = tube::grid(v[1], t.grid);
                (i[0], i[1]) = (plate, grid);
                (slopes[0][0], slopes[0][1]) = (by_plate, by_grid);
                (slopes[1][0], slopes[1][1]) = (0.0, slope);
            }
            Self::PushPull(t, share, _) => {
                // The load's voltage is taken from one plate and added to the other; its current is half the
                // difference.
                let screen = (share * v[3]).max(1.0);
                let (a, pa, ga) = t.plate(v[3] + 0.5 * v[0], v[1], screen);
                let (b, pb, gb) = t.plate(v[3] - 0.5 * v[0], v[2], screen);
                let (ia, sa) = tube::grid(v[1], t.grid);
                let (ib, sb) = tube::grid(v[2], t.grid);
                (i[0], i[1], i[2], i[3]) = (0.5 * (a - b), ia, ib, a + b);
                // How the screens' voltage changes the current is left to the next try: the supply is slow.
                *slopes = [
                    [0.25 * (pa + pb), 0.5 * ga, -0.5 * gb, 0.5 * (pa - pb)],
                    [0.0, sa, 0.0, 0.0],
                    [0.0, 0.0, sb, 0.0],
                    [0.5 * (pa - pb), ga, gb, pa + pb],
                ];
            }
            Self::Diodes(leak, sharp, _) => {
                let x = (v[0] / sharp).clamp(-60.0, 60.0);
                i[0] = 2.0 * leak * x.sinh();
                slopes[0][0] = 2.0 * leak * x.cosh() / sharp;
            }
        }
    }

    fn count(&self) -> usize {
        match self {
            Self::Diodes(..) => 1,
            Self::PushPull(..) => 4,
            _ => 2,
        }
    }

    /// The largest change worth trying at once, in volts.
    fn stride(&self) -> f64 {
        match self {
            Self::Diodes(_, sharp, _) => 2.5 * sharp,
            _ => 50.0,
        }
    }
}

/// The parts, to be put together with [`Circuit::solver`].
#[derive(Clone, Debug, Default)]
pub struct Circuit {
    nodes: usize,
    resistors: Vec<(Node, Node, f64)>,
    capacitors: Vec<(Node, Node, f64)>,
    coils: Vec<(Node, Node, f64)>,
    inputs: Vec<(Node, f64)>,
    amplifiers: Vec<[Node; 3]>,
    devices: Vec<Device>,
}

impl Circuit {
    pub fn node(&mut self) -> Node {
        self.nodes += 1;
        self.nodes
    }

    pub fn resistor(&mut self, a: Node, b: Node, ohms: f64) {
        // A control turned fully down still has a little.
        self.resistors.push((a, b, ohms.max(1.0)));
    }

    pub fn capacitor(&mut self, a: Node, b: Node, farads: f64) {
        self.capacitors.push((a, b, farads));
    }

    pub fn coil(&mut self, a: Node, b: Node, henries: f64) {
        self.coils.push((a, b, henries));
    }

    /// Holds a node at a voltage that is given at every step, in the order they were added, and that rests here.
    pub fn input(&mut self, node: Node, rest: f64) {
        self.inputs.push((node, rest));
    }

    /// An ideal operational amplifier: plus, minus, out.
    pub fn amplifier(&mut self, plus: Node, minus: Node, out: Node) {
        self.amplifiers.push([plus, minus, out]);
    }

    pub fn triode(&mut self, t: Triode, plate: Node, grid: Node, cathode: Node) {
        self.devices.push(Device::Triode(t, [plate, grid, cathode]));
    }

    pub fn pentode(&mut self, t: Pentode, plate: Node, grid: Node, cathode: Node, screen: f64) {
        self.devices
            .push(Device::Pentode(t, [plate, grid, cathode], screen));
    }

    /// An output stage. The voltage at `load` is the one across the whole primary of its transformer.
    pub fn push_pull(
        &mut self,
        t: Pentode,
        screens: f64,
        load: Node,
        grids: [Node; 2],
        supply: Node,
    ) {
        let nodes = [load, grids[0], grids[1], supply];
        self.devices.push(Device::PushPull(t, screens, nodes));
    }

    pub fn diodes(&mut self, a: Node, b: Node, leak: f64, sharp: f64) {
        self.devices.push(Device::Diodes(leak, sharp, [a, b]));
    }

    /// `rate` is steps a second. Starts at rest, with every capacitor charged.
    pub fn solver(&self, rate: f64, outputs: &[Node]) -> Solver {
        let mut s = Solver::build(self, rate, outputs);
        // At rest nothing flows into a capacitor, and a coil is a wire.
        let mut still = Solver::with(self, |_| 1e-12, |_| 1e6, outputs);
        let rest: Vec<f64> = self.inputs.iter().map(|i| i.1).collect();
        still.rest(&rest);
        s.volts.copy_from_slice(&still.volts);
        s.before.copy_from_slice(&still.volts);
        s.start(&still);
        s
    }
}

#[derive(Clone)]
pub struct Solver {
    devices: Vec<(Device, usize)>,
    states: usize,
    ports: usize,
    inputs: usize,
    /// Conductance of each part that remembers, and whether it is a coil.
    stores: Vec<(f64, bool)>,
    /// What each one carries over to the next step, as a current.
    held: Vec<f64>,
    across: Vec<f64>,
    /// Voltages across the stores, then the ports, then at the outputs, for each held current, input and port
    /// current in turn.
    table: Vec<f64>,
    /// Port voltages, the last answer, and the one before it.
    volts: Vec<f64>,
    before: Vec<f64>,
    flows: Vec<f64>,
    free: Vec<f64>,
    out: Vec<f64>,
    slopes: Vec<Slopes>,
    matrix: Vec<f64>,
    step: Vec<f64>,
    /// Steps that did not come to rest within the allowed tries.
    pub stuck: usize,
    /// Tries so far, to measure speed.
    pub tries: usize,
}

/// Gauss and Jordan's way to turn a matrix over, with the largest pivot first.
fn invert(mut a: Vec<f64>, n: usize) -> Vec<f64> {
    let mut b = vec![0.0; n * n];
    for i in 0..n {
        b[i * n + i] = 1.0;
    }
    for c in 0..n {
        let top = (c..n)
            .max_by(|x, y| a[x * n + c].abs().total_cmp(&a[y * n + c].abs()))
            .unwrap();
        assert!(
            a[top * n + c] != 0.0,
            "part of the circuit is not connected"
        );
        for k in 0..n {
            a.swap(c * n + k, top * n + k);
            b.swap(c * n + k, top * n + k);
        }
        let d = 1.0 / a[c * n + c];
        for k in 0..n {
            a[c * n + k] *= d;
            b[c * n + k] *= d;
        }
        for r in (0..n).filter(|r| *r != c) {
            let f = a[r * n + c];
            if f != 0.0 {
                for k in 0..n {
                    a[r * n + k] -= f * a[c * n + k];
                    b[r * n + k] -= f * b[c * n + k];
                }
            }
        }
    }
    b
}

impl Solver {
    fn build(c: &Circuit, rate: f64, outputs: &[Node]) -> Self {
        Self::with(c, |f| 2.0 * f * rate, |h| 0.5 / (h * rate), outputs)
    }

    fn with(
        c: &Circuit,
        capacitor: impl Fn(f64) -> f64,
        coil: impl Fn(f64) -> f64,
        outputs: &[Node],
    ) -> Self {
        let size = c.nodes + c.inputs.len() + c.amplifiers.len();
        let mut m = vec![0.0; size * size];
        let mut add = |r: Node, k: Node, x: f64| {
            if r != GROUND && k != GROUND {
                m[(r - 1) * size + k - 1] += x;
            }
        };
        let mut stores = Vec::new();
        let mut across = Vec::new();
        for &(a, b, f) in &c.capacitors {
            stores.push((capacitor(f), false));
            across.push((a, b));
        }
        for &(a, b, h) in &c.coils {
            stores.push((coil(h), true));
            across.push((a, b));
        }
        let kept = across.iter().zip(&stores).map(|((a, b), s)| (*a, *b, s.0));
        for (a, b, g) in kept.chain(c.resistors.iter().map(|&(a, b, r)| (a, b, 1.0 / r))) {
            add(a, a, g);
            add(b, b, g);
            add(a, b, -g);
            add(b, a, -g);
        }
        // Each held voltage, and each amplifier, adds a current to find.
        for (n, (node, _)) in c.inputs.iter().enumerate() {
            let extra = c.nodes + n + 1;
            add(*node, extra, 1.0);
            add(extra, *node, 1.0);
        }
        for (n, [plus, minus, out]) in c.amplifiers.iter().enumerate() {
            let extra = c.nodes + c.inputs.len() + n + 1;
            add(*out, extra, 1.0);
            add(extra, *plus, 1.0);
            add(extra, *minus, -1.0);
        }
        let inverse = invert(m, size);
        let mut devices = Vec::new();
        let mut ports = Vec::new();
        for d in &c.devices {
            devices.push((*d, ports.len()));
            ports.extend(d.ports());
        }
        let read = |node: Node, column: usize| {
            if node == GROUND || column == GROUND {
                0.0
            } else {
                inverse[(node - 1) * size + column - 1]
            }
        };
        // What a current from b to a, through the source, does to the voltage from p to q.
        let answer = |(p, q): (Node, Node), (a, b): (Node, Node)| {
            read(p, a) - read(p, b) - read(q, a) + read(q, b)
        };
        let mut table = Vec::new();
        let rows = across
            .iter()
            .chain(&ports)
            .copied()
            .chain(outputs.iter().map(|o| (*o, GROUND)));
        for row in rows {
            table.extend(across.iter().map(|a| answer(row, *a)));
            table.extend((0..c.inputs.len()).map(|n| answer(row, (c.nodes + n + 1, GROUND))));
            // A device takes its current out of the circuit.
            table.extend(ports.iter().map(|p| -answer(row, *p)));
        }
        let n = ports.len();
        Self {
            devices,
            states: stores.len(),
            ports: n,
            inputs: c.inputs.len(),
            held: vec![0.0; stores.len()],
            across: vec![0.0; stores.len()],
            stores,
            table,
            volts: vec![0.0; n],
            before: vec![0.0; n],
            flows: vec![0.0; n],
            free: vec![0.0; n],
            out: vec![0.0; outputs.len()],
            slopes: vec![[[0.0; 4]; 4]; c.devices.len()],
            matrix: vec![0.0; n * n],
            step: vec![0.0; n],
            stuck: 0,
            tries: 0,
        }
    }

    fn row(&self, r: usize) -> &[f64] {
        let wide = self.states + self.inputs + self.ports;
        &self.table[r * wide..(r + 1) * wide]
    }

    fn sum(&self, r: usize, inputs: &[f64], flows: bool) -> f64 {
        let row = self.row(r);
        let (held, rest) = row.split_at(self.states);
        let (given, ports) = rest.split_at(self.inputs);
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let ports = if flows { dot(ports, &self.flows) } else { 0.0 };
        dot(held, &self.held) + dot(given, inputs) + ports
    }

    /// Find the port voltages that agree with the devices. True if it came to rest.
    fn settle(&mut self, inputs: &[f64], tries: usize) -> bool {
        let n = self.ports;
        let wide = self.states + self.inputs + n;
        for p in 0..n {
            self.free[p] = self.sum(self.states + p, inputs, false);
        }
        for _ in 0..tries {
            self.tries += 1;
            for (k, (d, at)) in self.devices.iter().enumerate() {
                let slopes = &mut self.slopes[k];
                d.currents(&self.volts[*at..], &mut self.flows[*at..], slopes);
            }
            for p in 0..n {
                let start = (self.states + p) * wide + self.states + self.inputs;
                let effect = &self.table[start..start + n];
                let made: f64 = effect.iter().zip(&self.flows).map(|(a, b)| a * b).sum();
                self.step[p] = self.free[p] + made - self.volts[p];
                let row = &mut self.matrix[p * n..(p + 1) * n];
                for ((d, at), slopes) in self.devices.iter().zip(&self.slopes) {
                    let count = d.count();
                    for q in 0..count {
                        let by: f64 = (0..count).map(|r| effect[at + r] * slopes[r][q]).sum();
                        row[at + q] = -by;
                    }
                }
                row[p] += 1.0;
            }
            solve(&mut self.matrix, &mut self.step, n);
            let mut most = 0.0f64;
            for ((d, at), slopes) in self.devices.iter().zip(&self.slopes) {
                let limit = d.stride();
                let count = d.count();
                for p in *at..at + count {
                    most = most.max(self.step[p].abs() / limit);
                    self.step[p] = self.step[p].clamp(-limit, limit);
                    self.volts[p] += self.step[p];
                }
                // The currents at the new voltages. Once the step is small this is as good as working them out
                // again.
                for r in 0..count {
                    let more: f64 = (0..count).map(|q| slopes[r][q] * self.step[at + q]).sum();
                    self.flows[at + r] += more;
                }
            }
            if most < NEAR {
                return true;
            }
        }
        n == 0
    }

    fn rest(&mut self, inputs: &[f64]) {
        assert!(
            self.settle(inputs, 2000),
            "the circuit has no resting point"
        );
        for s in 0..self.states {
            self.across[s] = self.sum(s, inputs, true);
        }
    }

    fn start(&mut self, still: &Solver) {
        for s in 0..self.states {
            let (g, coil) = self.stores[s];
            // A coil at rest has no voltage but does have a current.
            self.held[s] = if coil {
                -still.across[s] * still.stores[s].0
            } else {
                g * still.across[s]
            };
        }
    }

    /// One step. Gives the voltages at the outputs.
    pub fn next(&mut self, inputs: &[f64]) -> &[f64] {
        // Begin where the voltages seem to be going.
        for (v, last) in self.volts.iter_mut().zip(&mut self.before) {
            let now = *v;
            *v += now - *last;
            *last = now;
        }
        if !self.settle(inputs, 40) {
            self.stuck += 1;
        }
        for o in 0..self.out.len() {
            self.out[o] = self.sum(self.states + self.ports + o, inputs, true);
        }
        // All voltages belong to the same moment, so nothing is written back until all are known.
        for s in 0..self.states {
            self.across[s] = self.sum(s, inputs, true);
        }
        for ((held, v), (g, coil)) in self.held.iter_mut().zip(&self.across).zip(&self.stores) {
            let twice = 2.0 * g * v;
            *held = if *coil { *held - twice } else { twice - *held };
        }
        &self.out
    }
}

/// Solves a x = b in place, by elimination.
fn solve(a: &mut [f64], b: &mut [f64], n: usize) {
    for c in 0..n {
        let top = (c..n)
            .max_by(|x, y| a[x * n + c].abs().total_cmp(&a[y * n + c].abs()))
            .unwrap();
        if top != c {
            for k in c..n {
                a.swap(c * n + k, top * n + k);
            }
            b.swap(c, top);
        }
        for r in c + 1..n {
            let f = a[r * n + c] / a[c * n + c];
            if f != 0.0 {
                for k in c..n {
                    a[r * n + k] -= f * a[c * n + k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    for r in (0..n).rev() {
        let done: f64 = (r + 1..n).map(|k| a[r * n + k] * b[k]).sum();
        b[r] = (b[r] - done) / a[r * n + r];
    }
}

#[cfg(test)]
mod tests {
    use super::super::tube::T12AX7;
    use super::*;
    use std::f64::consts::TAU;

    const RATE: f64 = 384_000.0;

    /// The exact answer at one frequency, by complex numbers and without any time steps: size in dB, and phase.
    fn exact(c: &Circuit, out: Node, hz: f64) -> f64 {
        type C = (f64, f64);
        let mul = |a: C, b: C| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        let div = |a: C, b: C| {
            let d = b.0 * b.0 + b.1 * b.1;
            ((a.0 * b.0 + a.1 * b.1) / d, (a.1 * b.0 - a.0 * b.1) / d)
        };
        let n = c.nodes + 1;
        let mut m = vec![vec![(0.0, 0.0); n + 1]; n];
        let mut add = |a: Node, b: Node, y: C| {
            for (r, k, s) in [(a, a, 1.0), (b, b, 1.0), (a, b, -1.0), (b, a, -1.0)] {
                if r != 0 && k != 0 {
                    m[r - 1][k - 1].0 += s * y.0;
                    m[r - 1][k - 1].1 += s * y.1;
                }
            }
        };
        c.resistors
            .iter()
            .for_each(|r| add(r.0, r.1, (1.0 / r.2, 0.0)));
        c.capacitors
            .iter()
            .for_each(|k| add(k.0, k.1, (0.0, TAU * hz * k.2)));
        c.coils
            .iter()
            .for_each(|l| add(l.0, l.1, (0.0, -1.0 / (TAU * hz * l.2))));
        let node = c.inputs[0].0 - 1;
        m[node][n - 1] = (1.0, 0.0);
        m[n - 1][node] = (1.0, 0.0);
        m[n - 1][n] = (1.0, 0.0);
        for k in 0..n {
            let size = |x: C| x.0.hypot(x.1);
            let top = (k..n)
                .max_by(|a, b| size(m[*a][k]).total_cmp(&size(m[*b][k])))
                .unwrap();
            m.swap(k, top);
            for r in (0..n).filter(|r| *r != k) {
                let f = div(m[r][k], m[k][k]);
                for q in k..=n {
                    let x = mul(f, m[k][q]);
                    m[r][q].0 -= x.0;
                    m[r][q].1 -= x.1;
                }
            }
        }
        let v = div(m[out - 1][n], m[out - 1][out - 1]);
        20.0 * v.0.hypot(v.1).log10()
    }

    /// The same, by running it.
    fn measured(c: &Circuit, out: Node, hz: f64) -> f64 {
        let mut s = c.solver(RATE, &[out]);
        let count = (RATE * (30.0 / hz).max(0.4)) as usize;
        let whole = ((RATE * 10.0 / hz) as usize).min(count / 2);
        let (mut a, mut b) = (0.0, 0.0);
        for i in 0..count {
            let w = TAU * hz * i as f64 / RATE;
            let v = s.next(&[w.sin()])[0];
            if i >= count - whole {
                a += v * w.sin();
                b += v * w.cos();
            }
        }
        20.0 * (2.0 * f64::hypot(a, b) / whole as f64).log10()
    }

    /// A tone control with capacitors, a resonance and a loaded output, at every part of the range.
    #[test]
    fn linear_circuits_are_exact() {
        let mut c = Circuit::default();
        let (i, top, low, mid, out) = (c.node(), c.node(), c.node(), c.node(), c.node());
        c.input(i, 0.0);
        c.capacitor(i, top, 250e-12);
        c.resistor(top, out, 125e3);
        c.resistor(out, low, 125e3);
        let slope = c.node();
        c.resistor(i, slope, 56e3);
        c.capacitor(slope, low, 20e-9);
        c.capacitor(slope, mid, 20e-9);
        c.resistor(low, mid, 100e3);
        c.resistor(mid, GROUND, 12.5e3);
        c.resistor(out, GROUND, 1e6);
        let mut coil = Circuit::default();
        let (a, b) = (coil.node(), coil.node());
        coil.input(a, 0.0);
        coil.resistor(a, b, 1000.0);
        coil.coil(b, GROUND, 0.1);
        coil.capacitor(b, GROUND, 1e-6);
        for hz in [40.0, 80.0, 200.0, 503.0, 1200.0, 3000.0, 8000.0] {
            for (c, out) in [(&c, out), (&coil, b)] {
                let (x, y) = (exact(c, out, hz), measured(c, out, hz));
                println!("{hz} Hz: {x:.3} and {y:.3} dB");
                assert!((x - y).abs() < 0.05);
            }
        }
    }

    /// One 12AX7 with the usual parts: 100k, 1.5k and 25 µF, from 250 V.
    #[test]
    fn a_gain_stage_is_like_its_data_sheet() {
        let mut c = Circuit::default();
        let (input, supply, plate, cathode, out) =
            (c.node(), c.node(), c.node(), c.node(), c.node());
        c.input(input, 0.0);
        c.input(supply, 250.0);
        c.resistor(supply, plate, 100e3);
        c.resistor(cathode, GROUND, 1500.0);
        c.capacitor(cathode, GROUND, 25e-6);
        c.triode(T12AX7, plate, input, cathode);
        c.capacitor(plate, out, 22e-9);
        c.resistor(out, GROUND, 1e6);
        let mut s = c.solver(RATE, &[out, plate, cathode]);
        let rest = s.next(&[0.0, 250.0]).to_vec();
        assert!(rest[0].abs() < 1e-3, "{rest:?}");
        let (mut top, mut low) = (0.0f64, 0.0f64);
        for i in 0..RATE as usize {
            let v = 0.05 * (TAU * 1000.0 * i as f64 / RATE).sin();
            let y = s.next(&[v, 250.0])[0];
            if i > RATE as usize / 2 {
                (top, low) = (top.max(y), low.min(y));
            }
        }
        let gain = (top - low) / 0.1;
        println!(
            "plate {:.0} V, cathode {:.2} V, gain {gain:.0}",
            rest[1], rest[2]
        );
        // The makers' tables of resistance-coupled stages give a gain of about 60 here.
        assert!((50.0..70.0).contains(&gain) && s.stuck == 0);
        // Driven far too hard it flattens, but it always finds an answer.
        for i in 0..RATE as usize / 4 {
            let y = s.next(&[20.0 * (TAU * 1000.0 * i as f64 / RATE).sin(), 250.0])[0];
            assert!(y.abs() < 250.0);
        }
        assert_eq!(s.stuck, 0);
    }

    /// The clipper measured by Yeh, Abel and Smith (DAFx 2007): 2.2k, 10 nF, 2.52 nA and 45.3 mV.
    #[test]
    fn diodes_clip_as_their_equation_says() {
        let mut c = Circuit::default();
        let (i, o) = (c.node(), c.node());
        c.input(i, 0.0);
        c.resistor(i, o, 2200.0);
        c.capacitor(o, GROUND, 10e-9);
        c.diodes(o, GROUND, 2.52e-9, 0.0453);
        let mut s = c.solver(RATE, &[o]);
        let mut top = 0.0f64;
        for k in 0..38_400 {
            top = top.max(s.next(&[4.5 * (TAU * 100.0 * k as f64 / RATE).sin()])[0]);
        }
        // Slowly enough for the capacitor not to matter, all the current goes through the diodes.
        let lost = (4.5 - top) / 2200.0 - 2.0 * 2.52e-9 * (top / 0.0453).sinh();
        println!("{top:.4} V");
        assert!(lost.abs() < 1e-5 && s.stuck == 0);
    }
}
