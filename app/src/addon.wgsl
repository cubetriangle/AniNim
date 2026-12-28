
// ---- what the app adds after an addon's effect (its own lines keep their numbers)
struct Scene {
    size: vec2<f32>,     // the camera frame, in scene pixels
    frame: f32,          // the current frame, from 1
    pass_index: i32,     // the pass being drawn, from 0
    passes: i32,         // how many there are
    pixel: f32,          // size of one pixel of the picture being made, in scene pixels
};
struct AninimP {
    w: u32, h: u32, has: u32, turn: u32,
    origin: vec2<f32>, size: vec2<f32>,
    frame: f32, scale: f32, passes: f32, flat_outside: f32,
    v: array<vec4<f32>, 4>,
};
@group(0) @binding(0) var<storage, read> aninim_a: array<u32>;
@group(0) @binding(1) var<storage, read> aninim_b: array<u32>;
@group(0) @binding(2) var<storage, read> aninim_c: array<u32>;
@group(0) @binding(3) var<storage, read_write> aninim_o: array<u32>;
@group(0) @binding(4) var<uniform> aninim_p: AninimP;
var<private> scene: Scene;
var<private> param: Param;

fn aninim_unpack(p: u32) -> vec4<f32> { return vec4<f32>(f32(p & 255u), f32((p >> 8u) & 255u), f32((p >> 16u) & 255u), f32(p >> 24u)) / 255.0; }
fn aninim_ta(x: i32, y: i32) -> vec4<f32> {
    if x < 0 || y < 0 || x >= i32(aninim_p.w) || y >= i32(aninim_p.h) { return vec4<f32>(0.0); }
    return aninim_unpack(aninim_a[u32(y) * aninim_p.w + u32(x)]);
}
fn aninim_tb(x: i32, y: i32) -> vec4<f32> {
    if x < 0 || y < 0 || x >= i32(aninim_p.w) || y >= i32(aninim_p.h) { return vec4<f32>(0.0); }
    return aninim_unpack(aninim_b[u32(y) * aninim_p.w + u32(x)]);
}
// A scene position in the picture; one that falls on a pixel is that pixel, exactly.
fn aninim_at(pos: vec2<f32>) -> vec2<f32> {
    let q = clamp(pos * aninim_p.scale + aninim_p.origin - 0.5, vec2<f32>(-4.0), vec2<f32>(1.0e6));
    let r = round(q);
    return select(q, r, abs(q - r) < vec2<f32>(0.002));
}
// The picture coming in (from the pass before, after the first one), premultiplied.
fn image(pos: vec2<f32>) -> vec4<f32> {
    if aninim_p.has == 0u { return vec4<f32>(0.0); }
    let q = aninim_at(pos);
    let f = floor(q);
    let t = q - f;
    let i = vec2<i32>(f);
    return mix(mix(aninim_ta(i.x, i.y), aninim_ta(i.x + 1, i.y), t.x), mix(aninim_ta(i.x, i.y + 1), aninim_ta(i.x + 1, i.y + 1), t.x), t.y);
}
// The picture as it was before the first pass.
fn original(pos: vec2<f32>) -> vec4<f32> {
    if aninim_p.has == 0u { return vec4<f32>(0.0); }
    let q = aninim_at(pos);
    let f = floor(q);
    let t = q - f;
    let i = vec2<i32>(f);
    return mix(mix(aninim_tb(i.x, i.y), aninim_tb(i.x + 1, i.y), t.x), mix(aninim_tb(i.x, i.y + 1), aninim_tb(i.x + 1, i.y + 1), t.x), t.y);
}
fn straight(c: vec4<f32>) -> vec4<f32> { return vec4<f32>(select(vec3<f32>(0.0), c.rgb / max(c.a, 1.0e-6), c.a > 0.0), c.a); }
fn premultiply(c: vec4<f32>) -> vec4<f32> { return vec4<f32>(c.rgb * c.a, c.a); }
fn luma(c: vec3<f32>) -> f32 { return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722)); }
fn rotate(v: vec2<f32>, degrees: f32) -> vec2<f32> {
    let a = radians(degrees);
    return vec2<f32>(v.x * cos(a) - v.y * sin(a), v.x * sin(a) + v.y * cos(a));
}
// A number from 0 to 1 for a whole position, always the same.
fn hash(p: vec2<f32>) -> f32 {
    let q = vec2<u32>(vec2<i32>(floor(p)));
    var h = q.x * 0x27d4eb2du + q.y * 0x165667b1u + 0x9e3779b9u;
    h = (h ^ (h >> 15u)) * 0x85ebca6bu;
    h = (h ^ (h >> 13u)) * 0xc2b2ae35u;
    return f32((h ^ (h >> 16u)) >> 8u) / 16777216.0;
}
// Smooth noise from 0 to 1, one bump per unit.
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let t = p - i;
    let s = t * t * (3.0 - 2.0 * t);
    return mix(mix(hash(i), hash(i + vec2<f32>(1.0, 0.0)), s.x), mix(hash(i + vec2<f32>(0.0, 1.0)), hash(i + vec2<f32>(1.0, 1.0)), s.x), s.y);
}

@compute @workgroup_size(8, 8)
fn aninim_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= aninim_p.w || id.y >= aninim_p.h { return; }
    scene = Scene(aninim_p.size, aninim_p.frame, i32(aninim_p.turn), i32(aninim_p.passes), 1.0 / aninim_p.scale);
    param = aninim_params();
    let pos = (vec2<f32>(id.xy) + 0.5 - aninim_p.origin) / aninim_p.scale;
    var c = clamp(effect(pos), vec4<f32>(0.0), vec4<f32>(1.0));
    if aninim_p.flat_outside > 0.5 && (pos.x < 0.0 || pos.y < 0.0 || pos.x > aninim_p.size.x || pos.y > aninim_p.size.y) { c = vec4<f32>(0.0); }
    // Premultiplied: no colour above the alpha.
    let q = vec4<u32>(clamp(vec4<f32>(min(c.rgb, vec3<f32>(c.a)), c.a) * 255.0 + 0.5, vec4<f32>(0.0), vec4<f32>(255.0)));
    aninim_o[id.y * aninim_p.w + id.x] = q.x | (q.y << 8u) | (q.z << 16u) | (q.w << 24u);
}
