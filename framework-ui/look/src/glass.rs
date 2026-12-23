use crate::backdrop::Backdrop;
use crate::tokens::{
    GLASS_EDGE_WIDTH, GLASS_HIGHLIGHT_FADE, GLASS_HIGHLIGHT_INSET, GLASS_OPACITY, SHADOW_BLUR, SHADOW_OFFSET,
    SHADOW_ROOM,
};
use crate::{Theme, params};
use gpui::{
    App, Bounds, Div, Hsla, ParentElement, Pixels, Rgba, SHADER_PARAMS, Styled, canvas, div, fill, linear_color_stop,
    linear_gradient, px, relative,
};

const SHADOW_SHADER: &str = concat!(
    include_str!("glass_shadow.wgsl"),
    "\nfn shade(p: vec2<f32>, size: vec2<f32>) -> vec4<f32> { return shadow(p, size); }\n"
);
const GLASS_SHADER: &str =
    concat!(include_str!("glass_shadow.wgsl"), include_str!("darkness.wgsl"), include_str!("glass_tint.wgsl"));
const SIGMA_PER_BLUR_RADIUS: f32 = 0.5;
const TO_THE_RIGHT: f32 = 90.0;

#[derive(Clone)]
pub struct Glass {
    radius: Pixels,
    tint_opacity: f32,
    shadow: f32,
    rim_cut: Pixels,
    behind: Option<(Backdrop, f32)>,
}

impl Glass {
    pub fn new(radius: Pixels) -> Self {
        Self { radius, tint_opacity: GLASS_OPACITY, shadow: 1.0, rim_cut: px(0.0), behind: None }
    }

    pub fn tint_opacity(mut self, opacity: f32) -> Self {
        self.tint_opacity = opacity;
        self
    }

    pub fn shadow(mut self, strength: f32) -> Self {
        self.shadow = strength.clamp(0.0, 1.0);
        self
    }

    pub fn rim_cut(mut self, cut: Pixels) -> Self {
        self.rim_cut = cut.max(px(0.0));
        self
    }

    // GPUI fades no shader with the element it is painted in, so the glass's own opacity comes with it:
    // https://github.com/ImperaLuna/gpui/blob/5445e6348ff1a76dc67a043eef18b8e8d1af3692/crates/gpui/src/window.rs#L6123
    pub fn over(mut self, behind: Option<Backdrop>, opacity: f32) -> Self {
        self.behind = behind.map(|behind| (behind, opacity.clamp(0.0, 1.0)));
        self
    }

    pub fn build(self, cx: &App) -> Div {
        let theme = Theme::of(cx);
        let Self { radius, tint_opacity, shadow, rim_cut, behind } = self;
        let inner_radius = (radius - GLASS_EDGE_WIDTH).max(px(0.0));
        let highlight = theme.glass_highlight();
        let fade = |from: Hsla, to: Hsla| {
            div().h_full().w(relative(GLASS_HIGHLIGHT_FADE)).bg(linear_gradient(
                TO_THE_RIGHT,
                linear_color_stop(from, 0.0),
                linear_color_stop(to, 1.0),
            ))
        };
        let tint = theme.glass_tint.alpha(tint_opacity);
        let shadow_color = theme.shadow().opacity(shadow);
        let glass = div().rounded(radius);
        let glass = match behind {
            Some((behind, opacity)) => glass.child(tinted(radius, shadow_color, tint, behind, opacity)),
            None if shadow > 0.0 => glass.bg(tint).child(shadow_under(radius, shadow_color)),
            None => glass.bg(tint),
        };
        let edge = div()
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .right(-rim_cut)
            .child(
                div().absolute().inset_0().rounded(radius).border(GLASS_EDGE_WIDTH).border_color(theme.glass_outline()),
            )
            .child(
                div()
                    .absolute()
                    .inset(GLASS_EDGE_WIDTH)
                    .rounded(inner_radius)
                    .border(GLASS_EDGE_WIDTH)
                    .border_color(theme.glass_inner_line()),
            );
        let edge = if rim_cut > px(0.0) {
            div().absolute().top_0().bottom_0().left_0().right(rim_cut).overflow_hidden().child(edge)
        } else {
            edge
        };
        glass.child(edge).child(
            div()
                .absolute()
                .top(GLASS_EDGE_WIDTH)
                .left(radius * GLASS_HIGHLIGHT_INSET)
                .right(radius * GLASS_HIGHLIGHT_INSET + rim_cut)
                .h(GLASS_EDGE_WIDTH)
                .flex()
                .child(fade(highlight.alpha(0.0), highlight))
                .child(div().h_full().flex_1().bg(highlight))
                .child(fade(highlight, highlight.alpha(0.0))),
        )
    }
}

fn shadow_under(radius: Pixels, color: Hsla) -> impl gpui::IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let rows = shadow_rows(bounds, radius, color, window.scale_factor());
            window.paint_shader(bounds, SHADOW_SHADER, params::rows(rows));
        },
    )
    .absolute()
    .inset(-SHADOW_ROOM)
}

fn tinted(radius: Pixels, shadow: Hsla, tint: Hsla, behind: Backdrop, opacity: f32) -> impl gpui::IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let rows = shadow_rows(bounds, radius, shadow, window.scale_factor());
            let all = tinted_params(rows, tint, opacity, &behind, bounds);
            if window.paint_shader_image(bounds, GLASS_SHADER, all, behind.picture()).is_err() {
                window.paint_shader(bounds, SHADOW_SHADER, params::rows(rows));
                window.paint_quad(fill(bounds.inset(SHADOW_ROOM), tint).corner_radii(radius));
            }
        },
    )
    .absolute()
    .inset(-SHADOW_ROOM)
}

fn tinted_params(
    [glass, fall, shadow]: [[f32; 4]; 3],
    tint: Hsla,
    opacity: f32,
    behind: &Backdrop,
    bounds: Bounds<Pixels>,
) -> [f32; SHADER_PARAMS] {
    let Rgba { r, g, b, .. } = Rgba::from(tint);
    let [bar, below] = behind.past_bar();
    params::rows([glass, fall, shadow, [r, g, b, opacity], behind.place(bounds), bar, below])
}

fn shadow_rows(bounds: Bounds<Pixels>, radius: Pixels, color: Hsla, scale: f32) -> [[f32; 4]; 3] {
    let device = |length: Pixels| f32::from(length) * scale;
    let half_width = device(bounds.size.width / 2.0 - SHADOW_ROOM).max(0.0);
    let half_height = device(bounds.size.height / 2.0 - SHADOW_ROOM).max(0.0);
    [
        [half_width, half_height, device(radius).min(half_width).min(half_height), 0.0],
        [device(SHADOW_OFFSET), device(SHADOW_BLUR) * SIGMA_PER_BLUR_RADIUS, 0.0, 0.0],
        params::color(color),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{black, point, size};

    #[test]
    fn the_shader_gets_the_glass_in_device_pixels() {
        let room = f32::from(SHADOW_ROOM);
        let bounds =
            Bounds { origin: point(px(0.0), px(0.0)), size: size(px(300.0 + 2.0 * room), px(200.0 + 2.0 * room)) };
        let rows = shadow_rows(bounds, px(24.0), black().alpha(0.35), 2.0);
        assert_eq!(rows, [[300.0, 200.0, 48.0, 0.0], [20.0, 30.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.35]]);
    }

    #[test]
    fn a_pill_s_radius_never_passes_half_its_height() {
        let room = f32::from(SHADOW_ROOM);
        let bounds =
            Bounds { origin: point(px(0.0), px(0.0)), size: size(px(200.0 + 2.0 * room), px(36.0 + 2.0 * room)) };
        let [glass, ..] = shadow_rows(bounds, px(500.0), black(), 1.0);
        assert_eq!(glass, [100.0, 18.0, 18.0, 0.0]);
    }
}
