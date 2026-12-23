// The glass and its shadow in one rectangle: the shadow as in
// glass_shadow.wgsl, and where that cuts the glass out, the tint, as dark as
// darkness.wgsl says. `glass.rs` paints it.
//
// quad.params, after the shadow's three:
//   [3] the tint's color, and how much of the glass shows
//   [4] where this rectangle is on the screen
//   [5] how far the darkness has turned; the bar's lower edge and where the
//       darkness below it is in full (both down the screen, 0 to 1), and the
//       height of the middle of the picture's last row for the bar
//   [6] the height of the middle of the picture's first row below the bar

// The bar goes by the wallpaper it is over and what is below it by the
// window there, so between the two rows the picture isn't read smoothly but
// over the few pixels of the bar's gap.
fn past_bar(y: f32) -> f32 {
    let edge = quad.params[5].y;
    let full = quad.params[5].z;
    let above = quad.params[5].w;
    let below = quad.params[6].x;
    if (y <= edge) {
        return min(y, above);
    }
    return max(y, mix(above, below, saturate((y - edge) / (full - edge))));
}

fn shade(p: vec2<f32>, size: vec2<f32>) -> vec4<f32> {
    let tint = quad.params[3];
    let on_glass = 1.0 - off_glass(p, size);
    let place = quad.params[4];
    let spot = place.xy + p / size * place.zw;
    let alpha = darkness_at(vec2<f32>(spot.x, past_bar(spot.y)), quad.params[5].x) * on_glass * tint.a;
    return shadow(p, size) + vec4<f32>(tint.rgb * alpha, alpha);
}
