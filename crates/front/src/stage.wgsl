// SPDX-License-Identifier: GPL-3.0-or-later
// The guitar rig: the amp in its room, the microphones before the speaker, and the board with the pedals.
// Followed ray by ray, and only when something changed.

struct Stage {
    // View: 0 room, 1 microphones, 2 pedals; width as a share of the height; height of a pixel; looks in a pixel each way.
    view: vec4f,
    // Amp, cabinet, room, amp on.
    amp: vec4f,
    // Gain, bass, middle, treble, each 0 to 1.
    knobs: vec4f,
    // Master, how much of B is heard, your place in metres.
    more: vec4f,
    // Kind, metres away, metres aside, angle in radians.
    a: vec4f,
    b: vec4f,
    // Width, length, height of the room.
    room: vec4f,
    cover: vec4f,
    cloth: vec4f,
    panel: vec4f,
    wall: vec4f,
    floor: vec4f,
    // The pedals: kind, on, how far moved, foot on it; then color.
    pedals: array<vec4f, 16>,
}
@group(0) @binding(0) var<uniform> c: Stage;

struct Corner { @builtin(position) at: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) i: u32) -> Corner {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return Corner(vec4f(p, 0.0, 1.0), p);
}

fn box3(p: vec3f, b: vec3f, r: f32) -> f32 {
    let d = abs(p) - b + r;
    return length(max(d, vec3f())) + min(max(d.x, max(d.y, d.z)), 0.0) - r;
}
fn box2(p: vec2f, b: vec2f) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2f())) + min(max(d.x, d.y), 0.0);
}
// A round bar along z.
fn bar(p: vec3f, r: f32, h: f32, round: f32) -> f32 {
    let d = vec2f(length(p.xy) - r, abs(p.z) - h) + round;
    return length(max(d, vec2f())) + min(max(d.x, d.y), 0.0) - round;
}
fn line(p: vec3f, a: vec3f, b: vec3f, r: f32) -> f32 {
    let w = b - a;
    return length(p - a - w * clamp(dot(p - a, w) / dot(w, w), 0.0, 1.0)) - r;
}
fn hash(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453); }
fn noise(p: vec2f) -> f32 {
    let i = floor(p);
    let f = fract(p) * fract(p) * (3.0 - 2.0 * fract(p));
    return mix(mix(hash(i), hash(i + vec2f(1.0, 0.0)), f.x), mix(hash(i + vec2f(0.0, 1.0)), hash(i + 1.0), f.x), f.y);
}
fn linear(v: vec3f) -> vec3f { return pow(v, vec3f(2.2)); }

const COVER = 1.0; const CLOTH = 2.0; const PANEL = 3.0; const KNOB = 4.0; const CONE = 5.0; const CHROME = 6.0; const DARK = 7.0;
const GOLD = 8.0; const LAMP = 9.0; const WOOD = 10.0; const SOFT = 11.0; const FLOOR = 12.0; const WALL = 13.0; const SIDE = 14.0;
const TOP = 15.0; const WHITE = 16.0; const SCREEN = 17.0; const PEDAL = 18.0; const WIRE = 19.0; const EDGE = 20.0;

fn near(a: vec2f, d: f32, m: f32) -> vec2f { return select(a, vec2f(d, m), d < a.x); }

fn cabinet() -> vec3f {
    switch i32(c.amp.y) {
        case 0: { return vec3f(0.52, 0.48, 0.25); }
        case 1: { return vec3f(0.72, 0.52, 0.27); }
        case 2: { return vec3f(0.76, 0.745, 0.355); }
        case 3: { return vec3f(0.60, 0.70, 0.45); }
        default: { return vec3f(0.62, 0.66, 0.42); }
    }
}
// The middle of the speaker with the microphones, and its size.
fn speaker() -> vec4f {
    switch i32(c.amp.y) {
        case 0: { return vec4f(0.0, 0.215, 0.0, 0.140); }
        case 1: { return vec4f(0.165, 0.225, 0.0, 0.140); }
        case 2: { return vec4f(0.165, 0.5375, 0.0, 0.140); }
        case 3: { return vec4f(0.0, 0.35, 0.0, 0.180); }
        default: { return vec4f(0.14, 0.47, 0.0, 0.118); }
    }
}
fn closed() -> bool { return c.amp.y > 1.5; }

fn one_speaker(p: vec3f, r: f32) -> vec2f {
    let q = length(p.xy);
    if q > r * 1.35 { return vec2f(max(q - r * 1.2, abs(p.z) - 0.1), CONE); }
    // The cone goes back towards the middle, where the cap sits.
    let deep = -0.012 - 0.055 * (1.0 - clamp(q / (r * 0.86), 0.0, 1.0));
    let ribs = 0.0012 * cos(q * 420.0) * smoothstep(r * 0.55, r * 0.8, q);
    var s = vec2f(max((p.z - deep - ribs) * 0.75, q - r * 0.88), CONE);
    let cap = length(p - vec3f(0.0, 0.0, -0.085)) - r * 0.36;
    s = near(s, max(cap, q - r * 0.27), DARK);
    let roll = length(vec2f(q - r * 0.89, p.z + 0.008)) - 0.009;
    s = near(s, roll, EDGE);
    let rim = max(abs(q - r) - r * 0.07, abs(p.z + 0.006) - 0.004) - 0.001;
    s = near(s, rim, CHROME);
    let a = atan2(p.y, p.x);
    let turn = (fract(a / 0.785398) - 0.5) * 0.785398;
    return near(s, length(vec3f(q * cos(turn) - r, q * sin(turn), p.z + 0.001)) - 0.0055, DARK);
}

fn amp(p: vec3f) -> vec2f {
    let size = cabinet();
    let head = vec3f(size.x * 0.94, 0.25, 0.24);
    let tall = size.y + select(0.0, head.y + 0.01, closed());
    let hull = box3(p - vec3f(0.0, tall * 0.5, -size.z * 0.5), vec3f(size.x, tall, size.z) * 0.5 + 0.06, 0.02);
    if hull > 0.12 { return vec2f(hull, COVER); }
    let strip = select(0.085, 0.0, closed());
    let middle = vec3f(0.0, size.y * 0.5 + 0.012, -size.z * 0.5);
    var body = box3(p - middle, size * vec3f(0.5, 0.5, 0.5) - vec3f(0.0, 0.012, 0.0), 0.018);
    // The front is let in, and the baffle with its speakers stands behind.
    let hole = box3(p - vec3f(0.0, (size.y - strip) * 0.5 + 0.012, 0.0), vec3f(size.x * 0.5 - 0.024, (size.y - strip) * 0.5 - 0.034, 0.03), 0.006);
    body = max(body, -hole);
    var r = vec2f(body, COVER);
    let at = speaker();
    let cloth_on = c.view.x < 0.5;
    if cloth_on {
        r = near(r, box3(p - vec3f(0.0, (size.y - strip) * 0.5 + 0.012, -0.020), vec3f(size.x * 0.5 - 0.026, (size.y - strip) * 0.5 - 0.036, 0.008), 0.004), CLOTH);
    } else {
        var q = p - at.xyz + vec3f(0.0, 0.0, 0.018);
        let apart = select(0.33, 0.28, c.amp.y > 3.5);
        let many = c.amp.y == 2.0 || c.amp.y == 4.0;
        if (many || c.amp.y == 1.0) && q.x < -apart * 0.5 { q.x += apart; }
        if many && q.y < -apart * 0.5 { q.y += apart; }
        let board = max(box3(p - vec3f(0.0, (size.y - strip) * 0.5 + 0.012, -0.034), vec3f(size.x * 0.5 - 0.02, (size.y - strip) * 0.5 - 0.03, 0.008), 0.001), at.w * 0.95 - length(q.xy));
        r = near(r, board, EDGE);
        let s = one_speaker(q, at.w);
        r = near(r, s.x, s.y);
    }
    // The panel: on the front of a head, or at the top of a combo.
    var face = vec3f(0.0, size.y - 0.045, 0.0);
    var wide = size.x * 0.5 - 0.03;
    if closed() {
        let h = p - vec3f(0.0, size.y + 0.01 + head.y * 0.5, -head.z * 0.5 - 0.01);
        r = near(r, max(box3(h, head * 0.5, 0.018), -box3(h - vec3f(0.0, 0.0, head.z * 0.5), vec3f(head.x * 0.5 - 0.022, head.y * 0.5 - 0.022, 0.02), 0.004)), COVER);
        r = near(r, box3(h - vec3f(0.0, 0.040, head.z * 0.5 - 0.018), vec3f(head.x * 0.5 - 0.024, 0.060, 0.006), 0.002), CLOTH);
        face = vec3f(0.0, size.y + 0.062, -0.022);
        wide = head.x * 0.5 - 0.024;
    }
    r = near(r, box3(p - face - vec3f(0.0, 0.0, 0.0), vec3f(wide, 0.036, 0.006), 0.002), PANEL);
    let q = p - face - vec3f(0.0, 0.0, 0.012);
    let step = 0.075;
    let n = clamp(round(q.x / step), -2.0, 2.0);
    let k = q - vec3f(n * step, 0.0, 0.0);
    r = near(r, bar(k, 0.0155 + 0.0008 * cos(atan2(k.y, k.x) * 14.0), 0.011, 0.003), KNOB);
    r = near(r, length(p - face - vec3f(wide - 0.05, 0.0, 0.008)) - 0.008, LAMP);
    r = near(r, line(p, face + vec3f(-wide + 0.05, -0.004, 0.0), face + vec3f(-wide + 0.05, 0.010, 0.022), 0.0045), CHROME);
    r = near(r, bar(p - face - vec3f(-wide + 0.10, 0.0, 0.004), 0.010, 0.005, 0.001), CHROME);
    // A handle on top, corners and feet.
    let top = p - vec3f(0.0, tall + 0.012, -size.z * 0.45);
    r = near(r, max(length(vec2f(length(top.xy * vec2f(0.32, 1.0)) - 0.030, top.z * 0.6)) - 0.008, -top.y - 0.012) * 0.7, EDGE);
    let e = abs(p - middle) - size * 0.5 + vec3f(0.018, 0.03, 0.018);
    r = near(r, max(length(max(e, vec3f())) - 0.0215, -min(e.x, min(e.y, e.z)) - 0.012), CHROME);
    return near(r, bar(vec3f(abs(p.x) - size.x * 0.4, p.z + size.z * 0.5 + select(-size.z * 0.36, size.z * 0.36, p.z < -size.z * 0.5), p.y - 0.012).xyz, 0.018, 0.014, 0.003), EDGE);
}

fn around_y(p: vec3f, a: f32) -> vec3f { return vec3f(p.x * cos(a) - p.z * sin(a), p.y, p.x * sin(a) + p.z * cos(a)); }

// A microphone looks along -z from its own place.
fn mic(p: vec3f, m: vec4f, side: f32) -> vec2f {
    let at = speaker();
    var q = p - vec3f(at.x + m.z * side, at.y, m.y + 0.004);
    let far = length(q - vec3f(0.0, 0.0, 0.06)) - 0.19;
    var r = vec2f(1e3, DARK);
    let foot = vec3f(0.16 * side, -at.y, 0.34);
    q = around_y(q, m.w * side);
    if far < 0.05 {
        switch i32(m.x) {
            case 0: {
                // Slim, with a slotted head.
                r = vec2f(bar(q - vec3f(0.0, 0.0, 0.019), 0.0165, 0.019, 0.005) + 0.0006 * cos(q.z * 900.0), CHROME);
                r = near(r, bar(q - vec3f(0.0, 0.0, 0.062), 0.0150 - 0.004 * smoothstep(0.03, 0.15, q.z), 0.030, 0.003), DARK);
                r = near(r, bar(q - vec3f(0.0, 0.0, 0.118), 0.0110, 0.030, 0.003), DARK);
                r = near(r, bar(q - vec3f(0.0, 0.0, 0.040), 0.0170, 0.002, 0.001), GOLD);
            }
            case 1: {
                // A ribbon: flat and upright, with slots.
                let slots = 0.0010 * cos(q.y * 700.0) * smoothstep(0.045, 0.03, abs(q.y - 0.015));
                r = vec2f(box3(q - vec3f(0.0, 0.015, 0.018), vec3f(0.024, 0.046, 0.016), 0.014) + slots, CHROME);
                r = near(r, box3(q - vec3f(0.0, -0.052, 0.018), vec3f(0.018, 0.028, 0.013), 0.010), DARK);
                r = near(r, box3(q - vec3f(0.0, -0.028, 0.018), vec3f(0.0250, 0.003, 0.0170), 0.003), GOLD);
            }
            case 3: {
                // Short and fat, like an egg.
                r = vec2f(bar(q - vec3f(0.0, 0.0, 0.030), 0.045, 0.030, 0.020) + 0.0008 * cos(q.x * 800.0) * cos(q.y * 800.0), DARK);
                r = near(r, bar(q - vec3f(0.0, 0.0, 0.085), 0.043 - 0.012 * smoothstep(0.06, 0.13, q.z), 0.040, 0.014), CHROME);
                r = near(r, bar(q - vec3f(0.0, 0.0, 0.058), 0.0465, 0.004, 0.002), GOLD);
            }
            default: {
                let tube = m.x > 3.5;
                let wide = select(0.022, 0.029, tube);
                let u = vec3f(q.x, q.z - wide, q.y);
                r = vec2f(bar(u - vec3f(0.0, 0.0, 0.010), wide, 0.030, 0.010) + 0.0005 * cos(u.z * 1200.0), select(CHROME, GOLD, tube));
                r = near(r, bar(u + vec3f(0.0, 0.0, select(0.060, 0.085, tube)), wide * 1.02, select(0.040, 0.066, tube), 0.004), select(CHROME, DARK, tube));
                r = near(r, bar(u + vec3f(0.0, 0.0, 0.021), wide * 1.06, 0.002, 0.001), select(DARK, CHROME, tube));
            }
        }
        // The clip.
        r = near(r, line(q, vec3f(0.0, -0.035, 0.085), vec3f(0.0, -0.010, 0.085), 0.006), DARK);
    } else { r = vec2f(far, DARK); }
    // The stand, turned with nothing: a boom down to a round foot.
    let w = p - vec3f(at.x + m.z * side, at.y, m.y + 0.004);
    let s = vec3f(0.085 * sin(m.w) * side, -0.035, 0.085 * cos(m.w));
    let knee = vec3f(foot.x, -0.16, foot.z);
    r = near(r, line(w, s, knee, 0.0055), CHROME);
    r = near(r, line(w, knee, foot, 0.0075), CHROME);
    r = near(r, length(w - knee) - 0.016, DARK);
    let g = w - foot;
    return near(r, bar(vec3f(g.x, g.z, g.y - 0.010), 0.085, 0.010, 0.006), DARK);
}

fn back() -> f32 { return -clamp(c.room.y * 0.12, 0.75, 4.0) - 0.3; }

fn things(p: vec3f) -> vec2f {
    let z = back();
    let half = c.room.x * 0.5;
    var r = vec2f(1e3, WOOD);
    switch i32(c.amp.z) {
        case 1: {
            // A bed with a pillow, and a lamp beside it.
            let q = p - vec3f(half - 0.62, 0.0, z + 1.1);
            r = near(r, box3(q - vec3f(0.0, 0.14, 0.0), vec3f(0.52, 0.08, 1.05), 0.02), WOOD);
            r = near(r, box3(q - vec3f(0.0, 0.32, 0.0), vec3f(0.50, 0.11, 1.02), 0.07), SOFT);
            r = near(r, box3(q - vec3f(0.0, 0.47, -0.76), vec3f(0.34, 0.07, 0.20), 0.065), WHITE);
            r = near(r, box3(q - vec3f(0.0, 0.45, -1.05), vec3f(0.54, 0.45, 0.03), 0.02), WOOD);
            let t = p - vec3f(-half + 0.45, 0.0, z + 0.35);
            r = near(r, box3(t - vec3f(0.0, 0.25, 0.0), vec3f(0.22, 0.25, 0.20), 0.01), WOOD);
            r = near(r, line(t, vec3f(0.0, 0.5, 0.0), vec3f(0.0, 0.72, 0.0), 0.012), CHROME);
            let s = vec2f(length(t.xz) - 0.15 + 0.25 * (t.y - 0.72), abs(t.y - 0.80) - 0.09);
            r = near(r, max(s.x, s.y) * 0.9, LAMP);
        }
        case 2: {
            // A sofa, a shelf and a carpet.
            let q = p - vec3f(-half + 1.35, 0.0, z + 0.62);
            r = near(r, box3(q - vec3f(0.0, 0.26, 0.0), vec3f(0.95, 0.16, 0.42), 0.06), SOFT);
            r = near(r, box3(q - vec3f(0.0, 0.52, -0.32), vec3f(0.95, 0.32, 0.13), 0.08), SOFT);
            r = near(r, box3(vec3f(abs(q.x) - 0.95, q.y - 0.36, q.z), vec3f(0.12, 0.26, 0.43), 0.07), SOFT);
            let h = p - vec3f(half - 0.75, 0.0, z + 0.2);
            r = near(r, max(box3(h - vec3f(0.0, 0.9, 0.0), vec3f(0.55, 0.9, 0.17), 0.01), -box3(vec3f(h.x, fract(h.y / 0.36) * 0.36 - 0.19, h.z - 0.06), vec3f(0.51, 0.16, 0.17), 0.005)), WOOD);
            let n = floor(h.x / 0.05);
            let shelf = floor(h.y / 0.36);
            r = near(r, max(box3(vec3f(h.x - n * 0.05 - 0.025, fract(h.y / 0.36) * 0.36 - 0.14, h.z), vec3f(0.021, 0.10 + 0.03 * hash(vec2f(n, shelf)), 0.10), 0.004), box3(h - vec3f(0.0, 0.9, 0.0), vec3f(0.50, 0.88, 0.17), 0.0)) * 0.7, SCREEN);
        }
        case 3: {
            // Doors along the walls, and lamps.
            let q = vec3f(half - abs(p.x), p.y, (fract((p.z - z) / 2.2) - 0.5) * 2.2);
            r = near(r, box3(q - vec3f(0.0, 1.02, 0.0), vec3f(0.03, 1.02, 0.42), 0.01), WOOD);
            r = near(r, length(q - vec3f(0.06, 1.0, 0.32)) - 0.03, GOLD);
            r = near(r, box3(p - vec3f(0.0, 1.0, z), vec3f(0.5, 1.0, 0.04), 0.01), WOOD);
        }
        case 4: {
            // A board on the wall and rows of desks at the sides.
            r = near(r, box3(p - vec3f(0.0, 1.5, z), vec3f(1.9, 0.62, 0.03), 0.01), SCREEN);
            r = near(r, max(box3(p - vec3f(0.0, 1.5, z), vec3f(1.95, 0.67, 0.045), 0.01), -box3(p - vec3f(0.0, 1.5, z), vec3f(1.9, 0.62, 0.1), 0.0)), WOOD);
            let q = vec3f(abs(p.x) - 2.2, p.y, (fract((p.z - z) / 1.2) - 0.5) * 1.2);
            r = near(r, box3(q - vec3f(0.0, 0.72, 0.0), vec3f(0.55, 0.015, 0.25), 0.005), WOOD);
            r = near(r, line(vec3f(abs(q.x), q.y, abs(q.z)), vec3f(0.5, 0.0, 0.22), vec3f(0.5, 0.72, 0.20), 0.014), CHROME);
            r = near(r, max(box3(q - vec3f(0.0, 0.62, 0.42), vec3f(0.20, 0.20, 0.012), 0.01), 0.5 - q.y), WOOD);
        }
        case 5: {
            // A curtain in folds behind the stage, and lights above.
            let fold = 0.10 * cos(p.x * 9.0) + 0.03 * cos(p.x * 23.0);
            r = near(r, (p.z - z - 0.25 - fold) * 0.55, SOFT);
            let q = vec3f((fract(p.x / 1.6) - 0.5) * 1.6, p.y - 3.6, p.z + 0.8);
            r = near(r, line(vec3f(0.0, q.y - 0.35, q.z), vec3f(), vec3f(0.0, 0.001, 0.0), 0.03), CHROME);
            r = near(r, bar(vec3f(q.x, q.z, q.y), 0.13, 0.20, 0.02), DARK);
            r = near(r, bar(vec3f(q.x, q.z, q.y + 0.2), 0.11, 0.01, 0.005), LAMP);
        }
        case 6: {
            // Foam on the walls, and monitors.
            let q = vec3f((fract(p.x / 0.12) - 0.5) * 0.12, p.y, p.z);
            let wedge = (p.z - z - 0.075 + abs(q.x) * 1.0) * 0.6;
            r = near(r, max(wedge, max(abs(p.y - 1.4) - 0.9, abs(p.x) - 1.7)), SOFT);
            let m = vec3f(abs(p.x) - 1.05, p.y, p.z - z - 0.45);
            r = near(r, box3(m - vec3f(0.0, 1.05, 0.0), vec3f(0.14, 0.22, 0.15), 0.012), DARK);
            r = near(r, bar(m - vec3f(0.0, 0.98, 0.15), 0.095, 0.006, 0.003), WHITE);
            r = near(r, line(m, vec3f(0.0, 0.0, 0.0), vec3f(0.0, 0.83, 0.0), 0.03), DARK);
        }
        case 7: {
            // Slats of wood, a piano under its cover, and a screen on wheels.
            let q = vec3f((fract(p.x / 0.22) - 0.5) * 0.22, p.y, p.z - z);
            r = near(r, max(box3(q, vec3f(0.065, 9.0, 0.06), 0.008), abs(p.y - 2.2) - 1.9), WOOD);
            let g = p - vec3f(-2.5, 0.0, z + 1.5);
            r = near(r, box3(g - vec3f(0.0, 0.85, 0.0), vec3f(0.75, 0.16, 0.9), 0.05), DARK);
            r = near(r, line(vec3f(abs(g.x), g.y, abs(g.z)), vec3f(0.6, 0.0, 0.7), vec3f(0.6, 0.8, 0.7), 0.045), DARK);
            let s = p - vec3f(2.3, 0.0, z + 1.1);
            r = near(r, box3(around_y(s, 0.4) - vec3f(0.0, 0.85, 0.0), vec3f(0.65, 0.75, 0.06), 0.02), SOFT);
        }
        case 8: {
            // Panels at different angles, tall curtains, and stools.
            let n = floor(p.x / 1.1);
            let q = vec3f((fract(p.x / 1.1) - 0.5) * 1.1, p.y, p.z - z);
            let lean = select(0.16, -0.16, fract(n * 0.5) > 0.25);
            r = near(r, max((q.z - 0.14 - q.x * lean) * 0.9, abs(p.y - 2.1) - 2.0), WOOD);
            let w = vec3f(abs(p.x) - 3.6, p.y, p.z - z);
            r = near(r, max((w.z - 0.45 - 0.08 * cos(w.x * 14.0)) * 0.6, abs(w.x) - 0.8), SOFT);
            let s = vec3f(abs(p.x + 0.2) - 1.7, p.y, p.z - z - 1.3);
            r = near(r, bar(vec3f(s.x, s.z, s.y - 0.66), 0.17, 0.025, 0.02), SOFT);
            r = near(r, line(s, vec3f(), vec3f(0.0, 0.65, 0.0), 0.02), CHROME);
            r = near(r, bar(vec3f(s.x, s.z, s.y - 0.01), 0.19, 0.01, 0.005), CHROME);
        }
        default: {}
    }
    return r;
}

fn room(p: vec3f) -> vec2f {
    var r = vec2f(p.y, FLOOR);
    if c.amp.z < 0.5 {
        // No room: a paper background that bends up.
        let q = vec2f(p.z + 2.2, p.y - 1.2);
        if q.x < 0.0 && q.y < 0.0 { return vec2f(1.2 - length(q), FLOOR); }
        return vec2f(min(p.y, p.z + 3.4), FLOOR);
    }
    r = near(r, p.z - back(), WALL);
    r = near(r, c.room.x * 0.5 - abs(p.x), SIDE);
    return near(r, c.room.z - p.y, TOP);
}

// The board: x across, y up in the picture, z towards the eye. One pedal is 1 wide.
const PLACE = 1.0;
fn board(p: vec3f) -> vec2f {
    // Rails of the board, with room for the cables between them.
    let y = (fract((p.y + 0.29) / 0.58) - 0.5) * 0.58;
    var r = vec2f(max(box3(vec3f(0.0, y, p.z + 0.07), vec3f(1.0, 0.245, 0.05), 0.02), abs(p.x) - 4.04), SIDE);
    r = near(r, p.z + 0.35, FLOOR);
    let n = clamp(floor(p.x + 4.0), 0.0, 7.0);
    for (var i = -1; i < 2; i++) {
        let k = i32(n) + i;
        if k < 0 || k > 7 { continue; }
        let s = c.pedals[k * 2];
        let q = p - vec3f(f32(k) - 3.5 + s.z, 0.0, 0.0);
        // Cables from one to the next; where the amp stands between, they go down.
        let hang = 0.05;
        if s.x < 0.5 {
            if k != 6 { r = near(r, line(q, vec3f(-0.5, 0.52, 0.06), vec3f(0.5, 0.52, 0.06), 0.028), WIRE); }
            continue;
        }
        let high = select(0.16, 0.20, s.x == 8.0);
        r = near(r, (box3(q - vec3f(0.0, 0.0, high * 0.5), vec3f(0.385 - 0.06 * q.z, 0.80 - 0.05 * q.z, high * 0.5), 0.05)) * 0.9, PEDAL + f32(k) * 0.01);
        // The foot switch on its nut.
        let f = q - vec3f(0.0, -0.57, high);
        r = near(r, bar(f - vec3f(0.0, 0.0, 0.015), 0.125 + 0.008 * cos(atan2(f.x, f.y) * 6.0), 0.018, 0.004), CHROME);
        r = near(r, bar(f - vec3f(0.0, 0.0, 0.075 - 0.03 * s.w), 0.088, 0.05, 0.022), CHROME);
        r = near(r, length(q - vec3f(0.0, 0.70, high + 0.005)) - 0.035, LAMP + 0.1 + f32(k) * 0.001);
        // Plugs at both sides.
        r = near(r, line(q, vec3f(-0.5, 0.52, 0.07), vec3f(0.5, 0.52, 0.07), 0.028), WIRE);
        r = near(r, line(vec3f(abs(q.x), q.y, q.z), vec3f(0.36, 0.52, 0.07), vec3f(0.44, 0.52, 0.07), 0.052), CHROME);
        let screw = vec3f(abs(q.x) - 0.32, abs(q.y) - 0.73, q.z - high);
        r = near(r, bar(screw, 0.026, 0.006, 0.003), CHROME);
    }
    return r;
}

fn map(p: vec3f) -> vec2f {
    if c.view.x > 1.5 { return board(p); }
    var r = room(p);
    if c.view.x < 0.5 {
        let t = things(p);
        r = near(r, t.x, t.y);
    }
    let a = amp(p);
    r = near(r, a.x, a.y);
    if c.amp.w < 0.5 { return r; }
    if c.more.y < 0.995 || c.view.x > 0.5 {
        let m = mic(p, c.a, 1.0);
        r = near(r, m.x * 0.9, m.y);
    }
    if c.more.y > 0.005 || c.view.x > 0.5 {
        let m = mic(p, c.b, -1.0);
        r = near(r, m.x * 0.9, m.y);
    }
    return r;
}

fn normal(p: vec3f, far: f32) -> vec3f {
    let e = vec2f(0.0006 + far * 0.0003, 0.0);
    return normalize(vec3f(map(p + e.xyy).x - map(p - e.xyy).x, map(p + e.yxy).x - map(p - e.yxy).x, map(p + e.yyx).x - map(p - e.yyx).x));
}

struct Skin { base: vec3f, shine: f32, white: f32, glow: vec3f }

fn planks(p: vec2f, wide: f32, color: vec3f) -> vec3f {
    let n = floor(p.x / wide);
    let along = p.y + hash(vec2f(n, 1.0)) * 3.0;
    let tone = hash(vec2f(n, floor(along / 1.6)));
    let grain = noise(vec2f(p.x * 90.0, p.y * 5.0 + n * 7.0));
    let gap = smoothstep(0.0, 0.004, abs(fract(p.x / wide + 0.5) - 0.5) * wide) * smoothstep(0.0, 0.004, abs(fract(along / 1.6 + 0.5) - 0.5) * 1.6);
    return color * (0.75 + 0.35 * tone + 0.25 * (grain - 0.5)) * mix(0.35, 1.0, gap);
}

fn skin(p: vec3f, m: f32) -> Skin {
    var s = Skin(linear(vec3f(0.11, 0.12, 0.14)), 30.0, 1.0, vec3f());
    let on = c.amp.w;
    if m >= PEDAL && m < WIRE {
        let k = i32(round((m - PEDAL) * 100.0));
        s.base = linear(c.pedals[k * 2 + 1].rgb) * (0.94 + 0.12 * hash(floor(p.xy * 260.0)));
        s.shine = 60.0;
        s.white = 0.7;
        return s;
    }
    if m > LAMP + 0.05 && m < WOOD {
        let k = i32(round((m - LAMP - 0.1) * 1000.0));
        let lit = c.pedals[k * 2].y;
        s.base = linear(mix(vec3f(0.25, 0.05, 0.05), vec3f(1.0, 0.16, 0.12), lit));
        s.glow = s.base * 2.0 * lit;
        return s;
    }
    switch i32(m) {
        case 1: {
            s.base = linear(c.cover.rgb) * (0.8 + 0.4 * noise(p.xy * 420.0 + p.z * 420.0));
            s.shine = 18.0; s.white = 0.35;
        }
        case 2: {
            let weave = 0.5 + 0.25 * cos(p.x * 900.0) + 0.25 * cos(p.y * 900.0);
            let mark = smoothstep(0.25, 0.5, abs(fract((p.x + p.y * 0.0) * 32.0) - 0.5));
            s.base = linear(c.cloth.rgb) * (0.55 + 0.35 * weave + 0.25 * mark);
            s.shine = 4.0; s.white = 0.15;
        }
        case 3: {
            s.base = linear(c.panel.rgb) * (0.92 + 0.12 * noise(vec2f(p.x * 6.0, p.y * 900.0)));
            s.shine = 50.0; s.white = 0.8;
        }
        case 4: {
            // Knobs with a mark that shows where they stand.
            let size = cabinet();
            let y = select(size.y - 0.045, size.y + 0.062, closed());
            let n = clamp(round(p.x / 0.075), -2.0, 2.0);
            let q = vec2f(p.x - n * 0.075, p.y - y);
            var v = c.more.x;
            if n < 1.5 { v = c.knobs[u32(n + 2.0)]; }
            let t = (v * 2.0 - 1.0) * 2.36;
            let w = vec2f(q.x * cos(t) - q.y * sin(t), q.x * sin(t) + q.y * cos(t));
            let mark = box2(w - vec2f(0.0, 0.008), vec2f(0.0012, 0.007));
            s.base = mix(vec3f(0.9), linear(vec3f(0.10, 0.09, 0.09)), smoothstep(0.0, 0.0008, mark));
            s.shine = 60.0;
        }
        case 5: {
            s.base = linear(vec3f(0.34, 0.31, 0.275)) * (0.8 + 0.4 * noise(p.xy * 300.0));
            s.shine = 6.0; s.white = 0.25;
        }
        case 6: { s.base = linear(vec3f(0.72, 0.75, 0.79)); s.shine = 80.0; s.white = 1.3; }
        case 7: { s.base = linear(vec3f(0.22, 0.225, 0.24)); s.shine = 40.0; s.white = 0.7; }
        case 8: { s.base = linear(vec3f(0.95, 0.74, 0.32)); s.shine = 70.0; s.white = 0.8; }
        case 9: {
            // The amp's own lamp is red; those of the room are warm.
            let own = p.z > -0.05 && abs(p.x) < 0.4 && p.y < 1.1;
            s.base = select(linear(vec3f(1.0, 0.86, 0.62)), linear(vec3f(0.95, 0.10, 0.06)), own);
            s.glow = s.base * select(1.2, 0.2 + 2.0 * on, own);
        }
        case 10: {
            let v = select(p.xy, p.zy, abs(p.x) > c.room.x * 0.5 - 0.1);
            s.base = linear(vec3f(0.56, 0.37, 0.22)) * (0.72 + 0.5 * noise(vec2f(v.x * 60.0, v.y * 4.0)));
            s.shine = 30.0; s.white = 0.35;
        }
        case 11: {
            var color = vec3f(0.22, 0.33, 0.52);
            if c.amp.z == 5.0 { color = vec3f(0.52, 0.08, 0.10); }
            if c.amp.z == 6.0 { color = vec3f(0.24, 0.26, 0.30); }
            if c.amp.z == 8.0 { color = vec3f(0.60, 0.42, 0.20); }
            if c.amp.z == 7.0 { color = vec3f(0.35, 0.40, 0.44); }
            s.base = linear(color) * (0.85 + 0.3 * noise(p.xy * 150.0 + p.z * 90.0));
            s.shine = 4.0; s.white = 0.12;
        }
        case 12: {
            let f = linear(c.floor.rgb);
            s.base = f * (0.92 + 0.16 * noise(p.xz * 60.0));
            s.white = 0.25;
            if c.view.x > 1.5 { s.base = linear(vec3f(0.16, 0.14, 0.13)) * (0.7 + 0.6 * noise(p.xy * 30.0)); s.white = 0.05; }
            else if c.floor.w == 1.0 { s.base = planks(p.xz, 0.14, f); s.white = 0.6; s.shine = 50.0; }
            else if c.floor.w == 2.0 { let t = fract(floor(p.x / 0.4) * 0.5 + floor(p.z / 0.4) * 0.5); s.base = f * select(1.0, 0.72, t > 0.25) * (0.95 + 0.1 * noise(p.xz * 30.0)); s.white = 0.8; s.shine = 60.0; }
            else if c.floor.w == 3.0 { s.base = f * (0.75 + 0.5 * noise(p.xz * 380.0)); s.white = 0.03; }
            // A carpet under the amp.
            let rug = box2(p.xz - vec2f(0.0, 0.1), vec2f(1.15, 0.75));
            if c.amp.z > 0.5 && c.view.x < 1.5 && rug < 0.0 && c.floor.w != 3.0 {
                let ring = smoothstep(0.02, 0.03, abs(rug + 0.12)) * smoothstep(0.01, 0.02, abs(rug + 0.19));
                let knot = noise(p.xz * 300.0);
                let star = cos(p.x * 24.0) * cos(p.z * 24.0);
                s.base = mix(linear(vec3f(0.85, 0.72, 0.48)), linear(mix(vec3f(0.48, 0.13, 0.12), vec3f(0.13, 0.20, 0.38), smoothstep(-0.1, 0.1, star))), ring) * (0.7 + 0.6 * knot);
                s.white = 0.03;
            }
        }
        case 13, 14, 15: {
            s.base = linear(c.wall.rgb) * (0.93 + 0.14 * noise(vec2f(p.x + p.z, p.y) * 9.0));
            s.white = 0.05;
            if i32(m) == 15 { s.base = mix(s.base, vec3f(0.6), 0.4); }
            if i32(m) != 15 && p.y < 0.10 && c.amp.z != 9.0 { s.base = linear(vec3f(0.85, 0.85, 0.84)); }
            if c.wall.w == 1.0 && i32(m) != 15 {
                let u = select(p.x, p.z, i32(m) == 14);
                let brick = vec2f(u / 0.24 + 0.5 * floor(p.y / 0.08), p.y / 0.08);
                let joint = min(smoothstep(0.0, 0.05, abs(fract(brick.x + 0.5) - 0.5)), smoothstep(0.0, 0.12, abs(fract(brick.y + 0.5) - 0.5)));
                s.base *= mix(0.6, 0.85 + 0.3 * hash(floor(brick)), joint);
            }
            // The window of the bedroom and the living room, at night.
            if (c.amp.z == 1.0 || c.amp.z == 2.0) && i32(m) == 13 {
                let w = p.xy - vec2f(-0.25, 1.55);
                let frame = box2(w, vec2f(0.55, 0.48));
                if frame < 0.05 {
                    let bar = min(abs(w.x), abs(w.y)) < 0.015 || frame > 0.0;
                    s.base = select(linear(mix(vec3f(0.10, 0.16, 0.32), vec3f(0.22, 0.30, 0.50), 0.5 - w.y)), vec3f(0.75), bar);
                    if !bar && hash(floor(w * 70.0)) > 0.992 { s.glow = vec3f(0.8); }
                }
            }
            if c.view.x > 1.5 { s.base = linear(vec3f(0.30, 0.31, 0.33)) * (0.9 + 0.2 * noise(vec2f(p.x * 4.0, p.y * 300.0))); s.white = 0.6; s.shine = 30.0; }
        }
        case 16: { s.base = linear(vec3f(0.90, 0.90, 0.88)); s.white = 0.15; }
        case 17: {
            s.base = linear(vec3f(0.10, 0.25, 0.19)) * (0.85 + 0.3 * noise(p.xy * 5.0));
            s.white = 0.05;
            if c.amp.z == 2.0 { let n = floor(p.x / 0.05); s.base = linear(0.25 + 0.55 * vec3f(hash(vec2f(n, 1.0)), hash(vec2f(n, 2.0)), hash(vec2f(n, 3.0)))); }
            // Notes that somebody left on the board.
            if c.amp.z == 4.0 {
                let stave = p.y - 1.55;
                if abs(stave) < 0.18 && abs(p.x) < 1.5 { s.base += vec3f(0.5) * smoothstep(0.006, 0.002, abs(fract(stave / 0.08 + 0.5) - 0.5) * 0.08); }
            }
        }
        case 19: { s.base = linear(vec3f(0.13, 0.14, 0.16)); s.shine = 20.0; s.white = 0.5; }
        case 20: { s.base = linear(vec3f(0.07, 0.07, 0.075)); s.shine = 14.0; s.white = 0.4; }
        default: {}
    }
    return s;
}

// Where the eye is and looks. The same numbers are in `smith.rs`, which finds the microphones with them.
fn ray(uv: vec2f) -> array<vec3f, 2> {
    if c.view.x > 1.5 {
        // From far above, a little from below the board; 8.3 places wide.
        let wide = 4.15;
        let down = vec3f(0.0, 0.30, -0.954);
        return array<vec3f, 2>(vec3f(uv.x * wide, uv.y * wide / c.view.y + 0.16, 0.0) - down * 2.0, down);
    }
    var eye: vec3f;
    var to: vec3f;
    var open: f32;
    if c.view.x < 0.5 {
        let far = clamp(1.15 + c.more.z * 0.32, 1.45, max(c.room.y + back() - 0.4, 1.9));
        eye = vec3f(min(c.room.x * 0.5 - 0.25, 0.38 * far), 0.80 + 0.12 * far, far);
        to = vec3f(0.0, 0.50 + 0.05 * far, -0.2);
        open = 0.34;
    } else {
        let at = speaker();
        eye = at.xyz + vec3f(0.62, 0.40, 1.05);
        to = at.xyz + vec3f(0.0, -0.03, 0.14);
        open = 0.24;
    }
    let f = normalize(to - eye);
    let r = normalize(cross(f, vec3f(0.0, 1.0, 0.0)));
    let u = cross(r, f);
    return array<vec3f, 2>(eye, normalize(f + (r * uv.x * c.view.y + u * uv.y) * open));
}

fn look(uv: vec2f) -> vec3f {
    let e = ray(uv);
    let d = e[1];
    var t = 0.0;
    var hit = vec2f();
    let flat = c.view.x > 1.5;
    for (var i = 0; i < 130; i++) {
        hit = map(e[0] + d * t);
        if hit.x < 0.0004 + t * 0.0003 { break; }
        t += hit.x;
        if t > 45.0 { break; }
    }
    let p = e[0] + d * t;
    let n = normal(p, t);
    let s = skin(p, hit.y);
    var sun = normalize(vec3f(-0.45, 0.75, 0.9));
    var reach = 1.0;
    var limit = 2.4;
    if !flat {
        // One light above the player, as strong as needed there.
        let lamp = vec3f(-0.9, min(c.room.z - 0.25, 2.6), 1.7);
        let way = lamp - p;
        sun = normalize(way);
        reach = 11.0 / (3.0 + dot(way, way));
        limit = min(limit, length(way) - 0.15);
    }
    var open = 0.0;
    let wide = select(0.035, 0.05, flat);
    for (var i = 1; i < 5; i++) {
        let w = f32(i) * wide;
        open += (w - map(p + n * w).x) / f32(i);
    }
    let sky = clamp(1.0 - open * select(5.5, 4.0, flat), 0.18, 1.0);
    var shade = 1.0;
    var g = 0.012;
    for (var i = 0; i < 26; i++) {
        let w = map(p + n * 0.003 + sun * g).x;
        shade = min(shade, 14.0 * w / g);
        g += clamp(w, 0.012, 0.22);
        if g > limit || shade < 0.02 { break; }
    }
    shade = clamp(shade, 0.0, 1.0);
    let half = normalize(sun - d);
    let bounce = reflect(d, n);
    let sheen = mix(linear(vec3f(0.30, 0.34, 0.42)), vec3f(1.0, 0.96, 0.90), smoothstep(-0.2, 0.9, bounce.y));
    let warm = select(vec3f(1.0, 0.93, 0.82), vec3f(1.0), flat);
    var light = s.base * (0.40 * sky * vec3f(0.85, 0.92, 1.05) + 1.05 * warm * max(dot(n, sun), 0.0) * shade * reach)
        + s.white * (sheen * 0.10 * sky + vec3f(0.5) * warm * pow(max(dot(n, half), 0.0), s.shine) * shade * min(reach, 1.0)) + s.glow;
    // The tubes glow through the back of the amp onto the wall when it is on.
    if c.view.x < 0.5 { light += s.base * linear(vec3f(1.0, 0.55, 0.22)) * c.amp.w * 0.25 * exp(-2.2 * length(p - vec3f(0.0, 0.5, back() * 0.7))); }
    return light;
}

@fragment fn fs(in: Corner) -> @location(0) vec4f {
    let n = i32(c.view.w);
    var sum = vec3f();
    for (var y = 0; y < n; y++) {
        for (var x = 0; x < n; x++) {
            let off = (vec2f(f32(x), f32(y)) + 0.5) / f32(n) - 0.5;
            let l = look(in.uv + off * 2.0 * vec2f(c.view.z / c.view.y, c.view.z));
            sum += pow(l / (1.0 + l * 0.18), vec3f(1.0 / 2.2));
        }
    }
    let edge = 1.0 - 0.16 * dot(in.uv, in.uv) * 0.5;
    return vec4f(min(sum / f32(n * n), vec3f(1.0)) * edge, 1.0);
}

// The finished picture, put where it belongs.
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var smooth_: sampler;
@fragment fn show(in: Corner) -> @location(0) vec4f {
    return textureSample(picture, smooth_, in.uv * vec2f(0.5, -0.5) + 0.5);
}
