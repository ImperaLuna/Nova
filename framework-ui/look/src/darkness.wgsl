// How dark glass is over each spot of the screen (`darkness.rs` works it
// out): the picture holds the darkness before the last copy of the screen in
// red and after it in green.
//
// `place` is where this rectangle is on the screen (left, top, width,
// height, 0 to 1), `turned` how far the darkness has turned from one to the
// other.

fn darkness_at(spot: vec2<f32>, turned: f32) -> f32 {
    let both = image(spot);
    return mix(both.r, both.g, turned);
}

fn darkness(p: vec2<f32>, size: vec2<f32>, place: vec4<f32>, turned: f32) -> f32 {
    return darkness_at(place.xy + p / size * place.zw, turned);
}
