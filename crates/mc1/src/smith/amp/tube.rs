// SPDX-License-Identifier: GPL-3.0-or-later
//! The currents in tubes and diodes.
//!
//! Tubes follow the equations and figures of Norman Koren, "Improved vacuum tube models for SPICE simulations"
//! (Glass Audio, 1996), which he fitted to the makers' published curves.

use std::sync::LazyLock;

/// Heat's share in a diode's curve, at room temperature, in volts.
const THERMAL: f64 = 0.02585;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Triode {
    /// Amplification factor.
    pub mu: f64,
    pub ex: f64,
    pub kg1: f64,
    pub kp: f64,
    pub kvb: f64,
    /// In the way of grid current, in ohms.
    pub grid: f64,
}

pub const T12AX7: Triode = Triode {
    mu: 100.0,
    ex: 1.4,
    kg1: 1060.0,
    kp: 600.0,
    kvb: 300.0,
    grid: 2000.0,
};

/// A beam tube or pentode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pentode {
    pub mu: f64,
    pub ex: f64,
    pub kg1: f64,
    pub kp: f64,
    pub kvb: f64,
    pub grid: f64,
}

pub const T6L6GC: Pentode = Pentode {
    mu: 8.7,
    ex: 1.35,
    kg1: 1460.0,
    kp: 48.0,
    kvb: 12.0,
    grid: 1000.0,
};

pub const TEL34: Pentode = Pentode {
    mu: 11.0,
    ex: 1.35,
    kg1: 650.0,
    kp: 60.0,
    kvb: 24.0,
    grid: 1000.0,
};

static T12AX7_HIGH: LazyLock<f64> = LazyLock::new(|| T12AX7.kp.powf(T12AX7.ex));

/// ln(1 + e^x) and its slope, safe for any x.
fn soft(x: f64) -> (f64, f64) {
    if x > 40.0 {
        (x, 1.0)
    } else {
        let e = x.exp();
        (e.ln_1p(), e / (1.0 + e))
    }
}

/// A smooth curve kept as points, with its slope. Between them a cubic is right to about nine digits.
struct Curve {
    from: f64,
    each: f64,
    points: Vec<[f64; 2]>,
}

impl Curve {
    fn new(from: f64, to: f64, each: f64, f: impl Fn(f64) -> (f64, f64)) -> Self {
        let points = (0..=((to - from) * each) as usize + 1).map(|i| {
            let (y, slope) = f(from + i as f64 / each);
            [y, slope / each]
        });
        Self {
            from,
            each,
            points: points.collect(),
        }
    }

    /// The value and its slope, or nothing outside the points.
    #[inline]
    fn at(&self, x: f64) -> Option<(f64, f64)> {
        let place = (x - self.from) * self.each;
        if place < 0.0 {
            return None;
        }
        let i = place as usize;
        let &[[a, da], [b, db]] = self.points.get(i..i + 2)? else {
            return None;
        };
        let t = place - i as f64;
        let c = 3.0 * (b - a) - 2.0 * da - db;
        let d = 2.0 * (a - b) + da + db;
        let y = a + t * (da + t * (c + t * d));
        Some((y, (da + t * (2.0 * c + 3.0 * t * d)) * self.each))
    }
}

/// ln(1 + e^x), raised to the power that this kind of tube has.
fn bent(x: f64, ex: f64) -> (f64, f64) {
    let (s, slope) = soft(x);
    let y = s.powf(ex);
    (y, if s > 0.0 { ex * y / s * slope } else { 0.0 })
}

struct Curves {
    ex: f64,
    bent: Curve,
}

/// For the two powers in use.
fn curve(x: f64, ex: f64) -> (f64, f64) {
    static ALL: LazyLock<[Curves; 2]> = LazyLock::new(|| {
        [T12AX7.ex, T6L6GC.ex].map(|ex| Curves {
            ex,
            bent: Curve::new(-30.0, 100.0, 32.0, |x| bent(x, ex)),
        })
    });
    if x < -30.0 {
        return (0.0, 0.0);
    }
    let known = ALL.iter().find(|c| c.ex == ex);
    known
        .and_then(|c| c.bent.at(x))
        .unwrap_or_else(|| bent(x, ex))
}

/// A plate's voltage raised to the triode's power, and its slope.
fn raised(volts: f64, ex: f64) -> (f64, f64) {
    static ALL: LazyLock<Curve> = LazyLock::new(|| {
        Curve::new(4.0, 700.0, 4.0, |v| {
            (v.powf(T12AX7.ex), T12AX7.ex * v.powf(T12AX7.ex - 1.0))
        })
    });
    let known = (ex == T12AX7.ex).then(|| ALL.at(volts)).flatten();
    known.unwrap_or_else(|| {
        let y = volts.powf(ex);
        (y, ex * y / volts)
    })
}

impl Triode {
    /// `kp` raised to the tube's power.
    fn high(&self) -> f64 {
        if *self == T12AX7 {
            *T12AX7_HIGH
        } else {
            self.kp.powf(self.ex)
        }
    }

    /// Current into the plate, and its slopes against the plate's and the grid's voltage. Voltages are from the
    /// cathode.
    pub fn plate(&self, plate: f64, grid: f64) -> (f64, f64, f64) {
        if plate <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let root = (self.kvb + plate * plate).sqrt();
        let (y, slope) = curve(self.kp * (1.0 / self.mu + grid / root), self.ex);
        let (high, rise) = raised(plate, self.ex);
        let size = 2.0 / (self.kg1 * self.high());
        let by_inside = size * high * slope * self.kp / root;
        (
            size * high * y,
            size * rise * y - by_inside * grid * plate / (root * root),
            by_inside,
        )
    }
}

impl Pentode {
    /// As for a triode, with the screen held at a steady voltage.
    pub fn plate(&self, plate: f64, grid: f64, screen: f64) -> (f64, f64, f64) {
        if plate <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let (y, slope) = curve(self.kp * (1.0 / self.mu + grid / screen), self.ex);
        let size = 2.0 / self.kg1 * raised(screen / self.kp, self.ex).0;
        let most = size * y;
        let knee = (plate / self.kvb).atan();
        let by_plate = most * self.kvb / (self.kvb * self.kvb + plate * plate);
        let by_grid = size * slope * self.kp / screen * knee;
        (most * knee, by_plate, by_grid)
    }
}

/// Current into a grid, once it is driven above its cathode, and its slope: a diode (1 nA) behind a resistance,
/// solved exactly.
pub fn grid(volts: f64, ohms: f64) -> (f64, f64) {
    const LEAK: f64 = 1e-9;
    // With w = i ohms / THERMAL, the diode and the resistance agree where w + ln w = x.
    let x = volts / THERMAL + (LEAK * ohms / THERMAL).ln();
    if x < -30.0 {
        return (0.0, 0.0);
    }
    let mut w = if x > 1.0 { x - x.ln() } else { x.exp() };
    for _ in 0..4 {
        w *= (1.0 + x - w.ln()) / (1.0 + w);
    }
    (w * THERMAL / ohms, w / (1.0 + w) / ohms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_12ax7_is_like_its_data_sheet() {
        // At 250 V on the plate and -2 V on the grid makers give 1.2 mA, 1600 µS and a gain of 100.
        let (i, by_plate, by_grid) = T12AX7.plate(250.0, -2.0);
        println!(
            "{:.3} mA, {:.0} µS, {:.0}",
            i * 1e3,
            by_grid * 1e6,
            by_grid / by_plate
        );
        assert!((0.9e-3..1.4e-3).contains(&i));
        assert!((1300e-6..1900e-6).contains(&by_grid));
        // Koren's fit is a little low here.
        assert!((85.0..110.0).contains(&(by_grid / by_plate)));
    }

    #[test]
    fn a_6l6gc_and_an_el34_are_like_their_data_sheets() {
        // 250 V on plate and screen, -14 V: 72 mA. 250 V and 250 V, -13.5 V: 100 mA.
        let six = T6L6GC.plate(250.0, -14.0, 250.0).0;
        let el = TEL34.plate(250.0, -13.5, 250.0).0;
        println!("{:.0} mA, {:.0} mA", six * 1e3, el * 1e3);
        assert!((0.055..0.090).contains(&six) && (0.075..0.125).contains(&el));
    }

    #[test]
    fn slopes_are_right() {
        let d = 1e-4;
        for (p, g) in [(250.0, -2.0), (60.0, 0.0), (150.0, -1.0), (5.0, 0.3)] {
            let (_, a, b) = T12AX7.plate(p, g);
            let near = |x: f64, y: f64| (x - y).abs() < 1e-3 * y.abs() + 1e-9;
            assert!(near(
                (T12AX7.plate(p + d, g).0 - T12AX7.plate(p - d, g).0) / (2.0 * d),
                a
            ));
            assert!(near(
                (T12AX7.plate(p, g + d).0 - T12AX7.plate(p, g - d).0) / (2.0 * d),
                b
            ));
            let (p, g) = (p, 10.0 * g);
            let (_, a, b) = T6L6GC.plate(p, g, 350.0);
            let at = |p, g| T6L6GC.plate(p, g, 350.0).0;
            assert!(near((at(p + d, g) - at(p - d, g)) / (2.0 * d), a));
            assert!(near((at(p, g + d) - at(p, g - d)) / (2.0 * d), b));
        }
        for v in [-0.4, 0.0, 0.3, 0.45, 1.0, 20.0] {
            let (i, slope) = grid(v, 2000.0);
            // The diode's own equation, less the voltage lost in the resistance.
            let diode = 1e-9 * ((v - i * 2000.0) / THERMAL).exp();
            assert!((i - diode).abs() < 1e-6 * i + 1e-15, "{v}: {i} {diode}");
            let d = 1e-6;
            let measured = (grid(v + d, 2000.0).0 - grid(v - d, 2000.0).0) / (2.0 * d);
            assert!((slope - measured).abs() < 1e-4 * slope + 1e-12, "{v}");
        }
    }
}
