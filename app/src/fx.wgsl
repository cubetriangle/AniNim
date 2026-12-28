// Effects on the GPU: each kernel does what its filter in node_fx.rs does on the CPU, step for
// step, so both give the same picture (within a unit for colours worked out in floating point).
// Pictures are premultiplied RGBA, one byte per channel, packed in a u32 (r in the low byte).
// Float pictures (the bloom's halved sizes) are four u32 per pixel holding f32 bits.

struct Params {
    w: u32, h: u32,      // the output's size
    bw: u32, bh: u32,    // the input's size, where it differs
    v: array<vec4<f32>, 3>,
    i: vec4<i32>,
};
@group(0) @binding(0) var<storage, read> a: array<u32>;
@group(0) @binding(1) var<storage, read> b: array<u32>;
@group(0) @binding(2) var<storage, read> c: array<u32>;
@group(0) @binding(3) var<storage, read_write> o: array<u32>;
@group(0) @binding(4) var<uniform> P: Params;

fn v(k: u32) -> f32 { return P.v[k / 4u][k % 4u]; }
fn unpack(p: u32) -> vec4<f32> { return vec4<f32>(f32(p & 255u), f32((p >> 8u) & 255u), f32((p >> 16u) & 255u), f32(p >> 24u)); }
fn unpacku(p: u32) -> vec4<u32> { return vec4<u32>(p & 255u, (p >> 8u) & 255u, (p >> 16u) & 255u, p >> 24u); }
fn packu(q: vec4<u32>) -> u32 { let m = min(q, vec4<u32>(255u)); return m.x | (m.y << 8u) | (m.z << 16u) | (m.w << 24u); }
// A float colour to bytes as Rust's `as u8` does: toward zero, held in 0..255.
fn packf(q: vec4<f32>) -> u32 { return packu(vec4<u32>(clamp(q, vec4<f32>(0.0), vec4<f32>(255.0)))); }
// Division as the CPU rounds it: the card's own may be a unit off in the last place, enough
// to put a colour on the other side of a step (Posterize).
fn div3(x: vec3<f32>, y: f32) -> vec3<f32> {
    let q = x / y;
    return q + fma(-q, vec3<f32>(y), x) / y;
}
fn rem_e(x: f32, m: f32) -> f32 { let r = x - m * trunc(x / m); return select(r, r + m, r < 0.0); }
fn round_away(x: f32) -> f32 { return sign(x) * floor(abs(x) + 0.5); }

// ---- sampling the input `a`, of size bw x bh, as `bilinear` does
fn texel(x: i32, y: i32) -> vec4<f32> {
    if x < 0 || y < 0 || x >= i32(P.bw) || y >= i32(P.bh) { return vec4<f32>(0.0); }
    return unpack(a[u32(y) * P.bw + u32(x)]);
}
fn bil(x: f32, y: f32) -> vec4<f32> {
    let fx = floor(x);
    let fy = floor(y);
    if fx < -1.0 || fx > f32(P.bw) || fy < -1.0 || fy > f32(P.bh) { return vec4<f32>(0.0); }
    let tx = x - fx;
    let ty = y - fy;
    let i = i32(fx);
    let j = i32(fy);
    let p = texel(i, j);
    let q = texel(i + 1, j);
    let r = texel(i, j + 1);
    let s = texel(i + 1, j + 1);
    let t = p + (q - p) * tx;
    let u = r + (s - r) * tx;
    return floor(t + (u - t) * ty + 0.5);
}

// ---- colours, straight alpha
fn hsv(c: vec3<f32>) -> vec3<f32> {
    let mx = max(max(c.x, c.y), c.z);
    let mn = min(min(c.x, c.y), c.z);
    let d = mx - mn;
    var h = 0.0;
    if d < 1e-6 { h = 0.0; }
    else if mx == c.x { h = rem_e((c.y - c.z) / d, 6.0); }
    else if mx == c.y { h = (c.z - c.x) / d + 2.0; }
    else { h = (c.x - c.y) / d + 4.0; }
    return vec3<f32>(h / 6.0, select(0.0, d / mx, mx > 0.0), mx);
}
fn from_hsv(h: vec3<f32>) -> vec3<f32> {
    var out = vec3<f32>(0.0);
    let ns = vec3<f32>(5.0, 3.0, 1.0);
    for (var n = 0u; n < 3u; n++) {
        let k = rem_e(ns[n] + h.x * 6.0, 6.0);
        out[n] = h.z - h.z * h.y * clamp(min(k, 4.0 - k), 0.0, 1.0);
    }
    return out;
}
fn luma(c: vec3<f32>) -> f32 { return 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z; }

@compute @workgroup_size(8, 8)
fn colour(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let k = id.y * P.w + id.x;
    let px = unpack(a[k]);
    if px.w == 0.0 { o[k] = a[k]; return; }
    let al = px.w;
    let kind = P.i.x;
    // The keys scale every channel, alpha too.
    if kind == 7 || kind == 8 {
        let cc = div3(px.xyz, al);
        var t = 0.0;
        if kind == 7 { t = (luma(cc) - v(0u)) / max(v(1u) - v(0u), 1e-3); }
        else {
            let d = sqrt((cc.x - v(0u)) * (cc.x - v(0u)) + (cc.y - v(1u)) * (cc.y - v(1u)) + (cc.z - v(2u)) * (cc.z - v(2u)));
            t = (d - v(3u)) / 0.1;
        }
        o[k] = packf(floor(px * clamp(t, 0.0, 1.0)));
        return;
    }
    var cc = div3(px.xyz, al);
    switch kind {
        case 0: {
            let q = hsv(cc);
            cc = from_hsv(vec3<f32>(rem_e(q.x + v(0u) / 360.0, 1.0), min(q.y * v(1u) / 100.0, 1.0), q.z * v(2u) / 100.0));
        }
        case 1: {
            for (var i = 0u; i < 3u; i++) {
                let t = v(i) / 100.0;
                cc[i] = cc[i] + t * 2.0 * cc[i] * (1.0 - cc[i]) + t * 0.15;
            }
        }
        case 2: {
            var t = v(1u) / 100.0;
            t = select(1.0 + t, 1.0 + 3.0 * t, t >= 0.0);
            cc = (cc - 0.5) * t + 0.5 + v(0u) / 100.0;
        }
        case 3: { cc = cc + (1.0 - 2.0 * cc) * v(0u) / 100.0; }
        case 4: {
            for (var i = 0u; i < 3u; i++) {
                let t = clamp((cc[i] - v(0u)) / max(v(1u) - v(0u), 1e-3), 0.0, 1.0);
                cc[i] = select(0.0, pow(t, 1.0 / v(2u)), t > 0.0);
            }
        }
        case 5: {
            let l = luma(cc);
            for (var i = 0u; i < 3u; i++) { cc[i] = cc[i] + (v(i) + (1.0 - v(i)) * l * l - cc[i]) * v(3u) / 100.0; }
        }
        case 6: {
            let n = round_away(v(0u)) - 1.0;
            for (var i = 0u; i < 3u; i++) { cc[i] = round_away(cc[i] * n) / n; }
        }
        default: {}
    }
    let rgb = floor(clamp(cc, vec3<f32>(0.0), vec3<f32>(1.0)) * al + 0.5);
    o[k] = packf(vec4<f32>(rgb, al));
}

// ---- box blur: three passes of each make `blur`; one thread per row or column, exact
@compute @workgroup_size(64)
fn hbox(@builtin(global_invocation_id) id: vec3<u32>) {
    let y = id.x;
    if y >= P.h { return; }
    let w = P.w;
    let r = u32(P.i.x);
    let n = 2u * r + 1u;
    var s = vec4<u32>(0u);
    for (var x = 0u; x < min(r, w); x++) { s += unpacku(a[y * w + x]); }
    for (var x = 0u; x < w; x++) {
        if x + r < w { s += unpacku(a[y * w + x + r]); }
        if x > r { s -= unpacku(a[y * w + x - r - 1u]); }
        o[y * w + x] = packu((s + vec4<u32>(n / 2u)) / n);
    }
}
@compute @workgroup_size(64)
fn vbox(@builtin(global_invocation_id) id: vec3<u32>) {
    let x = id.x;
    if x >= P.w { return; }
    let w = P.w;
    let h = P.h;
    let r = u32(P.i.x);
    let n = 2u * r + 1u;
    var s = vec4<u32>(0u);
    for (var y = 0u; y < min(r, h); y++) { s += unpacku(a[y * w + x]); }
    for (var y = 0u; y < h; y++) {
        if y + r < h { s += unpacku(a[(y + r) * w + x]); }
        if y > r { s -= unpacku(a[(y - r - 1u) * w + x]); }
        o[y * w + x] = packu((s + vec4<u32>(n / 2u)) / n);
    }
}

// a: the picture, b: it blurred
@compute @workgroup_size(8, 8)
fn sharpen(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let k = id.y * P.w + id.x;
    var p = unpack(a[k]);
    let g = unpack(b[k]);
    for (var i = 0u; i < 3u; i++) { p[i] = floor(clamp(p[i] + (p[i] - g[i]) * v(0u), 0.0, p.w)); }
    o[k] = packf(p);
}

// ---- moving pixels about
@compute @workgroup_size(8, 8)
fn directional(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let n = P.i.x;
    let len = v(0u);
    var s = vec4<f32>(0.0);
    for (var i = 0; i < n; i++) {
        let t = ((f32(i) + 0.5) / f32(n) - 0.5) * len;
        s += bil(f32(id.x) + v(1u) * t, f32(id.y) + v(2u) * t);
    }
    o[id.y * P.w + id.x] = packf(floor(s / f32(n) + 0.5));
}
@compute @workgroup_size(8, 8)
fn chromatic(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let x = f32(id.x);
    let y = f32(id.y);
    let r = bil(x + v(0u), y + v(1u));
    let g = bil(x, y);
    let bb = bil(x - v(0u), y - v(1u));
    o[id.y * P.w + id.x] = packf(vec4<f32>(r.x, g.y, bb.z, max(max(r.w, g.w), bb.w)));
}
// v: amplitude, wave number, phase, origin x, origin y
@compute @workgroup_size(8, 8)
fn wave(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let x = f32(id.x);
    let y = f32(id.y);
    let u = x + v(0u) * sin((y - v(4u)) * v(1u) + v(2u));
    let t = y + v(0u) * cos((x - v(3u)) * v(1u) + v(2u)) * 0.5;
    o[id.y * P.w + id.x] = packf(bil(u, t));
}
// v: cell size, origin x, origin y
@compute @workgroup_size(8, 8)
fn pixelate(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let n = v(0u);
    let u = u32(clamp((floor((f32(id.x) - v(1u)) / n) + 0.5) * n + v(1u), 0.0, f32(P.w) - 1.0));
    let t = u32(clamp((floor((f32(id.y) - v(2u)) / n) + 0.5) * n + v(2u), 0.0, f32(P.h) - 1.0));
    o[id.y * P.w + id.x] = a[t * P.w + u];
}

// ---- noise, as `fbm`
fn lattice(i: i32, j: i32, s: i32) -> f32 {
    var n = (bitcast<u32>(i) * 0x9E3779B1u) ^ (bitcast<u32>(j) * 0x85EBCA77u) ^ (bitcast<u32>(s) * 0xC2B2AE3Du);
    n = (n ^ (n >> 15u)) * 0x2C1B3C6Du;
    n = (n ^ (n >> 12u)) * 0x297A2D39u;
    return f32(n ^ (n >> 15u)) / 4294967296.0;
}
fn one(x: f32, y: f32, s: i32) -> f32 {
    let fi = floor(x);
    let fj = floor(y);
    var tx = x - fi;
    var ty = y - fj;
    tx = tx * tx * (3.0 - 2.0 * tx);
    ty = ty * ty * (3.0 - 2.0 * ty);
    let i = i32(fi);
    let j = i32(fj);
    let p = lattice(i, j, s) + (lattice(i + 1, j, s) - lattice(i, j, s)) * tx;
    let q = lattice(i, j + 1, s) + (lattice(i + 1, j + 1, s) - lattice(i, j + 1, s)) * tx;
    return p + (q - p) * ty;
}
fn octaves(x: f32, y: f32, s: i32) -> f32 {
    return (one(x, y, s) + 0.5 * one(x * 2.0, y * 2.0, s + 7) + 0.25 * one(x * 4.0, y * 4.0, s + 13)) / 1.75;
}
fn fbm(x: f32, y: f32, seed: f32) -> f32 {
    let f = seed - trunc(seed);
    let s = i32(floor(seed));
    let p = octaves(x, y, s);
    if f == 0.0 { return p; }
    return p + (octaves(x, y, s + 1) - p) * f;
}
// v: amplitude, 1 / grain, seed, origin x, origin y
@compute @workgroup_size(8, 8)
fn turbulence(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let x = f32(id.x);
    let y = f32(id.y);
    let u = (x - v(3u)) * v(1u);
    let t = (y - v(4u)) * v(1u);
    o[id.y * P.w + id.x] = packf(bil(x + v(0u) * (fbm(u, t, v(2u)) - 0.5), y + v(0u) * (fbm(u, t, v(2u) + 41.0) - 0.5)));
}
// The noise texture. v: grain in pixels, seed, contrast, origin x, origin y.
// i: canvas left, top; k (grid step, 1 for none); grid width. bw, bh: canvas right, bottom.
fn noise_at(x: f32, y: f32) -> f32 { return fbm((x - v(3u)) / v(0u), (y - v(4u)) / v(0u), v(1u)); }
@compute @workgroup_size(8, 8)
fn noise_grid(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let k = u32(P.i.z);
    o[id.y * P.w + id.x] = bitcast<u32>(noise_at(f32(u32(P.i.x) + id.x * k), f32(u32(P.i.y) + id.y * k)));
}
@compute @workgroup_size(8, 8)
fn noise(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let x0 = u32(P.i.x);
    let y0 = u32(P.i.y);
    let k = u32(P.i.z);
    let gw = u32(P.i.w);
    let x = id.x;
    let y = id.y;
    if x < x0 || y < y0 || x >= P.bw || y >= P.bh { o[y * P.w + x] = 0u; return; }
    var t = 0.0;
    if k <= 1u { t = noise_at(f32(x), f32(y)); }
    else {
        let i = (x - x0) / k;
        let j = (y - y0) / k;
        let tx = f32((x - x0) % k) / f32(k);
        let ty = f32((y - y0) % k) / f32(k);
        let q00 = bitcast<f32>(a[j * gw + i]);
        let q10 = bitcast<f32>(a[j * gw + i + 1u]);
        let q01 = bitcast<f32>(a[(j + 1u) * gw + i]);
        let q11 = bitcast<f32>(a[(j + 1u) * gw + i + 1u]);
        let p = q00 + (q10 - q00) * tx;
        let q = q01 + (q11 - q01) * tx;
        t = p + (q - p) * ty;
    }
    let g = u32(clamp((t - 0.5) * v(2u) + 0.5, 0.0, 1.0) * 255.0);
    o[y * P.w + x] = packu(vec4<u32>(g));
}

// ---- bloom, as `bloom` and the Glow filter
// What is bright enough to glow. v: threshold.
@compute @workgroup_size(8, 8)
fn bright(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let k = id.y * P.w + id.x;
    let p = unpack(a[k]);
    let l = max(max(p.x, p.y), p.z) / 255.0;
    var t = clamp((l - v(0u)) / max(1.0 - v(0u), 0.01), 0.0, 1.0);
    t = t * t * (3.0 - 2.0 * t);
    o[k] = packf(floor(p * t));
}
// A level's pixel, zero outside: packed bytes (i.y = 0) or floats (i.y = 1), of size bw x bh.
fn lv(x: i32, y: i32, w: u32, h: u32, floats: bool) -> vec4<f32> {
    if x < 0 || y < 0 || x >= i32(w) || y >= i32(h) { return vec4<f32>(0.0); }
    let k = u32(y) * w + u32(x);
    if floats { return vec4<f32>(bitcast<f32>(a[k * 4u]), bitcast<f32>(a[k * 4u + 1u]), bitcast<f32>(a[k * 4u + 2u]), bitcast<f32>(a[k * 4u + 3u])); }
    return unpack(a[k]);
}
fn put(k: u32, q: vec4<f32>) {
    o[k * 4u] = bitcast<u32>(q.x);
    o[k * 4u + 1u] = bitcast<u32>(q.y);
    o[k * 4u + 2u] = bitcast<u32>(q.z);
    o[k * 4u + 3u] = bitcast<u32>(q.w);
}
// Halved: each pixel the average of four.
@compute @workgroup_size(8, 8)
fn halve(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let floats = P.i.y == 1;
    let x = i32(id.x) * 2;
    let y = i32(id.y) * 2;
    var s = vec4<f32>(0.0);
    s += lv(x, y, P.bw, P.bh, floats);
    s += lv(x + 1, y, P.bw, P.bh, floats);
    s += lv(x, y + 1, P.bw, P.bh, floats);
    s += lv(x + 1, y + 1, P.bw, P.bh, floats);
    put(id.y * P.w + id.x, s * 0.25);
}
// The 1 2 1 blur of a level `a` (size w x h), across then down.
fn tent_row(x: i32, y: i32, floats: bool) -> vec4<f32> {
    if y < 0 || y >= i32(P.h) { return vec4<f32>(0.0); }
    return (lv(x - 1, y, P.w, P.h, floats) + 2.0 * lv(x, y, P.w, P.h, floats) + lv(x + 1, y, P.w, P.h, floats)) * 0.25;
}
fn tent(x: i32, y: i32, floats: bool) -> vec4<f32> {
    return (tent_row(x, y - 1, floats) + 2.0 * tent_row(x, y, floats) + tent_row(x, y + 1, floats)) * 0.25;
}
// The next smaller level `b` (bw x bh, floats) brought up to w x h, smoothly.
fn up(x: u32, y: u32) -> vec4<f32> {
    let u = (f32(x) + 0.5) * 0.5 - 0.5;
    let t = (f32(y) + 0.5) * 0.5 - 0.5;
    let fi = floor(u);
    let fj = floor(t);
    let tx = u - fi;
    let ty = t - fj;
    let i = i32(fi);
    let j = i32(fj);
    let p = bl(i, j);
    let q = bl(i + 1, j);
    let r = bl(i, j + 1);
    let s = bl(i + 1, j + 1);
    let m = p + (q - p) * tx;
    let n = r + (s - r) * tx;
    return m + (n - m) * ty;
}
fn bl(x: i32, y: i32) -> vec4<f32> {
    if x < 0 || y < 0 || x >= i32(P.bw) || y >= i32(P.bh) { return vec4<f32>(0.0); }
    let k = u32(y) * P.bw + u32(x);
    return vec4<f32>(bitcast<f32>(b[k * 4u]), bitcast<f32>(b[k * 4u + 1u]), bitcast<f32>(b[k * 4u + 2u]), bitcast<f32>(b[k * 4u + 3u]));
}
// One level built back up: its own blur, plus the smaller ones' (i.z = 1) brought up.
@compute @workgroup_size(8, 8)
fn gather(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    var q = tent(i32(id.x), i32(id.y), true);
    if P.i.z == 1 { q = up(id.x, id.y) + q; }
    put(id.y * P.w + id.x, q);
}
// The picture `c` with its glow added. a: the bright part (bytes). i.x: 0 the bright part as it
// is, 1 its blur, 2 its blur plus the smaller levels `b` brought up. v: level scale, intensity.
@compute @workgroup_size(8, 8)
fn glow(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= P.w || id.y >= P.h { return; }
    let k = id.y * P.w + id.x;
    var g = vec4<f32>(0.0);
    if P.i.x == 0 { g = unpack(a[k]); }
    else {
        g = tent(i32(id.x), i32(id.y), false);
        if P.i.x == 2 { g = up(id.x, id.y) + g; }
        g = g * v(0u);
    }
    var p = unpack(c[k]);
    p = floor(min(p + g * v(1u), vec4<f32>(255.0)));
    p.w = max(p.w, max(max(p.x, p.y), p.z));
    o[k] = packf(p);
}
