// An edge tab's fillet: a square with a quarter of a circle cut out, as dark
// as darkness.wgsl says. `fillet.rs` paints it.
//
// quad.params:
//   [0] the circle's middle (x, y) and radius in device pixels, how far the
//       darkness has turned
//   [1] the tint's color
//   [2] where this rectangle is on the screen

fn shade(p: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let circle = quad.params[0];
    let cover = saturate(length(p - circle.xy) - circle.z + 0.5);
    let alpha = darkness(p, size, quad.params[2], circle.w) * cover;
    return vec4<f32>(quad.params[1].rgb * alpha, alpha);
}
