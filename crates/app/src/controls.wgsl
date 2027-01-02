// SPDX-License-Identifier: GPL-3.0-or-later
// Knobs and buttons as solid models, followed ray by ray in the pixels they cover.

struct Control {
    // Kind, value from 0 to 1, pointed at, pressed.
    state: vec4f,
    color: vec4f,
    // Width of a pixel; lit.
    more: vec4f,
}
@group(0) @binding(0) var<uniform> c: Control;

struct Corner { @builtin(position) at: vec4f, @location(0) uv: vec2f }

@vertex fn vs(@builtin(vertex_index) i: u32) -> Corner {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u)) * 2.0 - 1.0;
    return Corner(vec4f(p, 0.0, 1.0), p * 1.12);
}

fn box2(p: vec2f, b: vec2f) -> f32 {
    let d = abs(p) - b;
    return length(max(d, vec2f())) + min(max(d.x, d.y), 0.0);
}

fn disc(p: vec3f, r: f32, h: f32, round: f32) -> f32 {
    let d = vec2f(length(p.xy) - r, abs(p.z) - h) + round;
    return length(max(d, vec2f())) + min(max(d.x, d.y), 0.0) - round;
}

fn play(p: vec2f) -> f32 {
    // A triangle pointing right.
    let q = vec2f(p.x + 0.13, abs(p.y));
    return max(-q.x - 0.12, dot(q - vec2f(0.55, 0.0), vec2f(0.515, 0.857)));
}

fn symbol(p: vec2f) -> f32 {
    switch i32(c.state.x) {
        case 1: { return play(p) - 0.03; }
        case 2: { return box2(p, vec2f(0.27)) - 0.04; }
        case 3: { return min(play(vec2f(-p.x - 0.06, p.y)), box2(p + vec2f(0.42, 0.0), vec2f(0.055, 0.34))) - 0.02; }
        default: { return length(p) - 0.33; }
    }
}

fn extrude(d: f32, z: f32, h: f32) -> f32 {
    let w = vec2f(d, abs(z) - h);
    return min(max(w.x, w.y), 0.0) + length(max(w, vec2f()));
}

const SWEEP = 2.36;

// Distance, and which material.
fn map(p: vec3f) -> vec2f {
    if c.state.x == 5.0 {
        // The cap of a fader, hollowed for a finger.
        let body = box2(p.xy, vec2f(0.46, 0.78)) - 0.06;
        let high = 0.16 + 0.24 * p.y * p.y;
        let cap = (extrude(body, p.z - 0.1, high) - 0.02) * 0.8;
        let mark = (extrude(box2(p.xy, vec2f(0.5, 0.05)), p.z - 0.1, high + 0.02) - 0.02) * 0.8;
        if mark < cap { return vec2f(mark, 2.0); }
        return vec2f(cap, 1.0);
    }
    let ring = vec2f(disc(p + vec3f(0.0, 0.0, 0.12), 1.0, 0.12, 0.05), 0.0);
    if c.state.x == 0.0 {
        let a = atan2(p.x, p.y);
        let grip = 0.016 * cos(a * 24.0) * smoothstep(0.5, 0.2, p.z);
        let cap = disc(p - vec3f(0.0, 0.0, 0.24), 0.68 + grip - 0.06 * p.z, 0.26, 0.07) * 0.85;
        let t = (c.state.y * 2.0 - 1.0) * SWEEP;
        let q = vec2f(p.x * cos(t) - p.y * sin(t), p.x * sin(t) + p.y * cos(t));
        let mark = extrude(box2(q - vec2f(0.0, 0.4), vec2f(0.045, 0.2)) - 0.01, p.z - 0.5, 0.03);
        var r = ring;
        if cap < r.x { r = vec2f(cap, 1.0); }
        if mark < r.x { r = vec2f(mark, 2.0); }
        return r;
    }
    let q = p + vec3f(0.0, 0.0, c.state.w * 0.14);
    let cap = disc(q - vec3f(0.0, 0.0, 0.14), 0.84, 0.16, 0.08);
    let sign = extrude(symbol(q.xy), q.z - 0.32, 0.05) - 0.015;
    var r = ring;
    if cap < r.x { r = vec2f(cap, 1.0); }
    if sign < r.x { r = vec2f(sign, 2.0); }
    return r;
}

fn normal(p: vec3f) -> vec3f {
    let e = vec2f(0.002, 0.0);
    return normalize(vec3f(map(p + e.xyy).x - map(p - e.xyy).x, map(p + e.yxy).x - map(p - e.yxy).x, map(p + e.yyx).x - map(p - e.yyx).x));
}

fn linear(v: vec3f) -> vec3f { return pow(v, vec3f(2.2)); }

const DOWN = vec3f(0.0, 0.30, -0.954);

fn look(uv: vec2f) -> vec4f {
    var p = vec3f(uv.x, uv.y + 0.02, 0.0) - DOWN * 2.0;
    var hit = vec2f();
    for (var i = 0; i < 70; i++) {
        hit = map(p);
        if hit.x < 0.001 { break; }
        p += DOWN * hit.x;
        if p.z < -0.6 { return vec4f(); }
    }
    if hit.x > 0.01 { return vec4f(); }
    let n = normal(p);
    let sun = normalize(vec3f(-0.45, 0.75, 0.9));
    // Brushed metal in navy, chrome, or the control's own color.
    var base = linear(vec3f(0.09, 0.19, 0.33));
    var shine = 24.0;
    var glow = vec3f();
    // Colored parts keep their color: less white light on them.
    var white = 1.0;
    if hit.y == 1.0 {
        base = linear(vec3f(0.80, 0.84, 0.89));
        shine = 46.0;
    } else if hit.y == 2.0 {
        base = linear(c.color.rgb);
        glow = base * 0.25 * c.more.y;
        white = 0.12;
    } else if c.state.x == 0.0 && length(p.xy) > 0.80 && length(p.xy) < 0.93 {
        // The scale around a knob, lit up to its value.
        let a = atan2(p.x, p.y) / SWEEP * 0.5 + 0.5;
        if a > 0.0 && a < 1.0 {
            let on = a <= c.state.y;
            base = select(linear(vec3f(0.22, 0.33, 0.48)), linear(c.color.rgb), on);
            glow = select(vec3f(), base * 0.2, on);
            white = select(1.0, 0.12, on);
        }
    } else if c.more.y > 0.0 && length(p.xy) > 0.88 {
        base = linear(c.color.rgb);
        glow = base * 0.3 * c.more.y;
        white = 0.12;
    }
    // How much of the sky a place sees: dark in the corners between parts.
    var open = 0.0;
    for (var i = 1; i < 5; i++) {
        let d = f32(i) * 0.05;
        open += (d - map(p + n * d).x) / f32(i);
    }
    let sky = clamp(1.0 - open * 4.0, 0.25, 1.0);
    var shade = 1.0;
    var s = 0.03;
    for (var i = 0; i < 14; i++) {
        let d = map(p + sun * s).x;
        shade = min(shade, 9.0 * d / s);
        s += clamp(d, 0.02, 0.12);
    }
    shade = clamp(shade, 0.25, 1.0);
    let half = normalize(sun - DOWN);
    let bounce = reflect(DOWN, n);
    let room = mix(linear(vec3f(0.35, 0.45, 0.60)), vec3f(1.0), smoothstep(-0.3, 0.8, bounce.y));
    let light = base * (0.42 * sky + 0.85 * max(dot(n, sun), 0.0) * shade) * (1.0 + 0.16 * c.state.z)
        + white * (room * 0.13 * sky + vec3f(0.55) * pow(max(dot(n, half), 0.0), shine) * shade) + glow;
    return vec4f(pow(min(light, vec3f(1.0)), vec3f(1.0 / 2.2)), 1.0);
}

@fragment fn fs(in: Corner) -> @location(0) vec4f {
    // Nine looks in each pixel, for smooth edges.
    var sum = vec4f();
    for (var y = -1; y < 2; y++) {
        for (var x = -1; x < 2; x++) {
            sum += look(in.uv + vec2f(f32(x), f32(y)) * c.more.x / 3.0);
        }
    }
    return sum / 9.0;
}
