// SPDX-License-Identifier: GPL-3.0-or-later
// Knobs and buttons as solid models, followed ray by ray in the pixels they cover.

struct Control {
    // Kind, value from 0 to 1, pointed at, pressed.
    state: vec4f,
    color: vec4f,
    // Width of a pixel; lit; style of a knob; width of the place as a share of its height.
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

fn turned(p: vec2f) -> vec2f {
    let t = (c.state.y * 2.0 - 1.0) * SWEEP;
    return vec2f(p.x * cos(t) - p.y * sin(t), p.x * sin(t) + p.y * cos(t));
}

// Cap and mark of a knob in one of the old styles.
fn styled(p: vec3f) -> vec2f {
    let q = turned(p.xy);
    let a = atan2(p.x, p.y);
    var cap: f32;
    var mark: f32;
    switch i32(c.more.z) {
        case 1: {
            // A pointer like the head of a chicken, on a round foot.
            let wide = mix(0.33, 0.045, clamp((q.y + 0.5) / 1.35, 0.0, 1.0));
            let beak = extrude(box2(q - vec2f(0.0, 0.14), vec2f(wide, 0.68)) * 0.8 - 0.04, p.z - 0.30, 0.24 - 0.06 * q.y) - 0.02;
            cap = min(disc(p - vec3f(0.0, 0.0, 0.08), 0.54, 0.10, 0.05), beak) * 0.8;
            mark = extrude(box2(q - vec2f(0.0, 0.42), vec2f(0.035, 0.30)), p.z - 0.33, 0.24 - 0.06 * q.y);
        }
        case 2: {
            // Soft rubber, narrower at the top.
            cap = disc(p - vec3f(0.0, 0.0, 0.24), 0.74 - 0.36 * smoothstep(0.0, 0.5, p.z), 0.28, 0.10) * 0.7;
            mark = extrude(box2(q - vec2f(0.0, 0.32), vec2f(0.05, 0.16)) - 0.01, p.z - 0.5, 0.045);
        }
        case 3: {
            cap = disc(p - vec3f(0.0, 0.0, 0.2), 0.70, 0.22, 0.10) * 0.9;
            mark = extrude(length(q - vec2f(0.0, 0.46)) - 0.08, p.z - 0.42, 0.03);
        }
        default: {
            // Bakelite with deep grooves.
            let grip = 0.045 * cos(a * 10.0) * smoothstep(0.55, 0.15, p.z);
            cap = disc(p - vec3f(0.0, 0.0, 0.26), 0.66 + grip - 0.14 * p.z, 0.30, 0.10) * 0.75;
            mark = extrude(box2(q - vec2f(0.0, 0.30), vec2f(0.05, 0.28)) - 0.01, p.z - 0.55, 0.03);
        }
    }
    if mark < cap { return vec2f(mark, 2.0); }
    return vec2f(cap, 1.0);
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
    if c.state.x == 8.0 {
        // A switch: a lever in a nut.
        let nut = disc(p - vec3f(0.0, 0.0, 0.02), 0.52 + 0.03 * cos(atan2(p.x, p.y) * 6.0), 0.14, 0.05);
        let end = vec3f(0.0, (c.state.y * 2.0 - 1.0) * 0.62, 0.52);
        let t = clamp(dot(p, end) / dot(end, end), 0.0, 1.0);
        let lever = length(p - end * t) - mix(0.11, 0.19, t);
        var r = vec2f(min(ring.x, nut), 0.0);
        if nut < ring.x { r.y = 3.0; }
        if lever < r.x { r = vec2f(lever * 0.9, 1.0); }
        return r;
    }
    if c.state.x == 0.0 && c.more.z > 0.0 {
        let s = styled(p);
        if s.x < ring.x { return s; }
        return ring;
    }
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
    if c.more.z > 0.0 { base = linear(vec3f(0.11, 0.12, 0.14)); }
    if hit.y == 3.0 {
        base = linear(vec3f(0.55, 0.58, 0.62));
    } else if hit.y == 1.0 {
        base = linear(vec3f(0.80, 0.84, 0.89));
        shine = 46.0;
        if c.state.x == 0.0 {
            switch i32(c.more.z) {
                case 1: { base = linear(vec3f(0.15, 0.14, 0.14)); shine = 40.0; }
                case 2: { base = linear(vec3f(0.23, 0.24, 0.26)); shine = 6.0; white = 0.5; }
                case 3: { base = linear(vec3f(0.24, 0.27, 0.33)); shine = 60.0; }
                case 4: { base = linear(vec3f(0.25, 0.14, 0.09)); shine = 50.0; }
                default: {}
            }
        }
    } else if hit.y == 2.0 && (c.more.z == 1.0 || c.more.z == 4.0) && c.state.x == 0.0 {
        base = linear(vec3f(0.96, 0.92, 0.82));
        white = 0.3;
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
            glow = select(vec3f(), base * select(0.2, 0.7, c.more.z == 3.0), on);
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

fn hash(p: vec2f) -> f32 { return fract(sin(dot(p, vec2f(127.1, 311.7))) * 43758.5453); }

// The front of a device: brushed metal with a rim and a screw in each corner. p is in points, size is half of it.
fn plate(p: vec2f, size: vec2f, pixel: f32) -> vec4f {
    let d = box2(p, size - 7.0) - 7.0;
    let inside = clamp(0.5 - d / pixel, 0.0, 1.0);
    if inside <= 0.0 { return vec4f(); }
    let base = linear(c.color.rgb);
    // Long scratches across, and a soft light from above.
    let row = floor(p.y / 0.7);
    let x = p.x / 90.0 + hash(vec2f(row, 3.0)) * 50.0;
    let scratch = mix(hash(vec2f(floor(x), row)), hash(vec2f(floor(x) + 1.0, row)), smoothstep(0.0, 1.0, fract(x))) - 0.5;
    let light = 1.0 + 0.16 * p.y / size.y + 0.10 * cos(p.x / size.x * 2.6) + scratch * 0.14;
    var color = base * light;
    // The rim, lit from above.
    let rim = smoothstep(-4.0, -1.0, d);
    let up = clamp((p.y + size.y * 0.0) / size.y * 1.4, -1.0, 1.0);
    color = mix(color, base * (1.0 + 0.9 * up) + vec3f(0.05) * max(up, 0.0), rim);
    let q = vec2f(abs(p.x) - size.x + 15.0, abs(p.y) - size.y + 15.0);
    let r = length(q);
    if r < 7.5 {
        let turn = hash(sign(p) + 5.0) * 3.0;
        let s = vec2f(q.x * sign(p.x), q.y * sign(p.y));
        let slot = abs(s.x * sin(turn) + s.y * cos(turn));
        let head = vec3f(0.42, 0.44, 0.47) * (0.75 + 0.45 * s.y / 6.0) * mix(0.25, 1.0, smoothstep(0.6, 1.2, slot));
        color = mix(mix(head, color * 0.35, smoothstep(5.2, 6.0, r)), color, smoothstep(6.6, 7.5, r));
    }
    return vec4f(pow(color, vec3f(1.0 / 2.2)) * inside, inside);
}

// A tube with glowing wires, as bright as the value says.
fn tube(uv: vec2f) -> vec4f {
    let p = vec2f(uv.x * c.more.w, uv.y);
    let hot = c.state.y;
    let soft = c.more.x * 1.2;
    // Base with a ring.
    let foot = box2(p + vec2f(0.0, 0.80), vec2f(0.33, 0.13)) - 0.03;
    let around = length(p * vec2f(1.0, 0.75) - vec2f(0.0, -0.05));
    // The light around it ends before the edge of its place.
    let rest = smoothstep(c.more.w, c.more.w * 0.72, abs(p.x)) * smoothstep(1.0, 0.75, abs(p.y));
    var out = vec4f(linear(vec3f(1.0, 0.45, 0.10)) * exp(-around * 2.6) * hot * 0.5 * rest, 0.0);
    let y = clamp(p.y, -0.52, 0.42);
    let off = vec2f(p.x, p.y - y);
    let d = length(off) - 0.40;
    let cover = clamp(0.5 - d / soft, 0.0, 1.0);
    if cover > 0.0 {
        let z = sqrt(max(0.16 - dot(off, off), 0.0)) / 0.40;
        let n = normalize(vec3f(off / 0.40, z + 0.02));
        var inner = vec3f(0.012, 0.014, 0.018);
        let cage = box2(p - vec2f(0.0, -0.06), vec2f(0.20, 0.40)) - 0.02;
        let ribs = 0.5 + 0.5 * cos(p.y * 70.0);
        inner = mix(inner, vec3f(0.10, 0.105, 0.115) * (0.5 + 0.5 * z) * (0.7 + 0.3 * ribs), clamp(0.5 - cage / soft, 0.0, 1.0));
        // Wires behind a slit in the plates.
        let wire = exp(-abs(abs(p.x) - 0.045) * 60.0) * smoothstep(0.36, 0.30, abs(p.y + 0.06));
        let halo = exp(-length(vec2f(p.x * 1.6, (p.y + 0.06) * 0.8)) * 5.0);
        inner += linear(vec3f(1.0, 0.62, 0.20)) * wire * (0.12 + 2.2 * hot) + linear(vec3f(1.0, 0.38, 0.08)) * halo * hot * 1.1;
        // Silver at the top, and light on the glass.
        inner = mix(inner, vec3f(0.30, 0.31, 0.34) * (0.4 + 0.6 * n.y), smoothstep(0.52, 0.72, p.y));
        let edge = pow(1.0 - z, 3.0);
        let shine = pow(max(dot(n, normalize(vec3f(-0.55, 0.35, 0.75))), 0.0), 60.0) * 0.9 + exp(-abs(p.x + 0.25) * 45.0) * smoothstep(0.45, 0.1, abs(p.y)) * 0.22;
        inner += vec3f(0.20, 0.24, 0.30) * edge * 0.7 + vec3f(shine);
        out = mix(out, vec4f(inner, 1.0), cover);
    }
    let f = clamp(0.5 - foot / soft, 0.0, 1.0);
    let round = sqrt(max(1.0 - p.x * p.x / 0.14, 0.0));
    out = mix(out, vec4f(vec3f(0.09, 0.07, 0.06) * (0.3 + round) + vec3f(0.2) * pow(round, 12.0) * smoothstep(0.05, 0.0, abs(p.y + 0.70)), 1.0), f);
    return vec4f(pow(min(out.rgb, vec3f(1.0)), vec3f(1.0 / 2.2)), out.a);
}

@fragment fn fs(in: Corner) -> @location(0) vec4f {
    if c.state.x == 6.0 {
        let size = c.state.yz * 0.5;
        return plate(in.uv / 1.12 * size, size, c.more.x);
    }
    if c.state.x == 7.0 { return tube(in.uv / 1.12); }
    // Nine looks in each pixel, for smooth edges.
    var sum = vec4f();
    for (var y = -1; y < 2; y++) {
        for (var x = -1; x < 2; x++) {
            sum += look(in.uv + vec2f(f32(x), f32(y)) * c.more.x / 3.0);
        }
    }
    return sum / 9.0;
}
