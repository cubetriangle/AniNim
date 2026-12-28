// Called for every pixel: `pos` is its place in the scene, in pixels, (0, 0) at the top left of
// the camera frame. Give back its colour, premultiplied, from 0 to 1.
fn effect(pos: vec2<f32>) -> vec4<f32> {
    let c = image(pos);
    let along = rotate(pos, param.angle).x / param.size;
    let dark = step(0.5, fract(along));
    // Premultiplied: multiplying rgb only darkens, the transparency stays.
    return vec4<f32>(c.rgb * (1.0 - dark * param.amount), c.a);
}
