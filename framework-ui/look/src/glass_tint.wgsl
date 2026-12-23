// The glass and its shadow in one rectangle: the shadow as in
// glass_shadow.wgsl, and where that cuts the glass out, the tint, as dark as
// darkness.wgsl says. `glass.rs` paints it.
//
// quad.params, after the shadow's three:
//   [3] the tint's color, and how much of the glass shows
//   [4] where this rectangle is on the screen
//   [5] how far the darkness has turned

fn shade(p: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let tint = quad.params[3];
    let on_glass = 1.0 - off_glass(p, size);
    let alpha = darkness(p, size, quad.params[4], quad.params[5].x) * on_glass * tint.a;
    return shadow(p, size) + vec4<f32>(tint.rgb * alpha, alpha);
}
