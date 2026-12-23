use crate::logic::CapsuleBox;
use crate::motion::LiquidMotion;
use crate::tokens::{
    GLOW, GLOW_DEPTH, LIQUID_MUTED_OPACITY, LIQUID_OPACITY, MENISCUS, MENISCUS_REACH, RIM_LIT_OPACITY, RIM_SHADE,
    RIM_WIDTH, SHEEN_FADE, SHEEN_OPACITY, SPECK_GLOW, SPECK_GLOW_MAX, SPECK_RADIUS, SPECK_RADIUS_RANGE, SPECKS, STREAK,
    STREAK_AT, STREAK_FADE, STREAK_WIDTH, WALL,
};
use gpui::{Bounds, Hsla, Pixels, Rgba, SHADER_PARAMS, Window};
use nova_look::tokens::{FG_DIM_OPACITY, SHADOW_BLUR, SHADOW_OFFSET};
use nova_look::{Backdrop, DARKNESS_SHADER, Theme, mix};
use std::sync::LazyLock;

const NOWHERE: [f32; 4] = [0.0; 4];
const LIQUID: &str = include_str!("liquid.wgsl");
const EVEN_GLASS: &str = "\nfn glass_alpha(p: vec2<f32>, size: vec2<f32>) -> f32 { return quad.params[8].w; }\n";
const DARKENED_GLASS: &str = "\nfn glass_alpha(p: vec2<f32>, size: vec2<f32>) -> f32 {
    return darkness(p, size, quad.params[13], quad.params[8].w);
}\n";
static EVEN: LazyLock<String> = LazyLock::new(|| [LIQUID, EVEN_GLASS].concat());
static DARKENED: LazyLock<String> = LazyLock::new(|| [LIQUID, DARKNESS_SHADER, DARKENED_GLASS].concat());

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub capsule: CapsuleBox,
    pub swell: f32,
    pub muted: f32,
    pub rim: bool,
}

#[derive(Clone)]
pub struct Glass {
    pub behind: Option<Backdrop>,
    pub theme: Theme,
}

pub fn paint(bounds: Bounds<Pixels>, look: &Look, motion: &LiquidMotion, glass: &Glass, window: &mut Window) {
    let colors = Colors::of(&glass.theme, look);
    let scale = window.scale_factor();
    let darkened = glass.behind.as_ref().is_some_and(|behind| {
        let tint = colors.glass.alpha(behind.turned());
        let params = params(look, motion, &Colors { glass: tint, place: behind.place(bounds), ..colors }, scale);
        window.paint_shader_image(bounds, &DARKENED, params, behind.picture()).is_ok()
    });
    if !darkened {
        window.paint_shader(bounds, &EVEN, params(look, motion, &colors, scale));
    }
}

#[derive(Clone, Copy)]
struct Colors {
    glass: Hsla,
    sheen: Hsla,
    rim_lit: Hsla,
    liquid: Hsla,
    shadow: Hsla,
    place: [f32; 4],
}

impl Colors {
    fn of(theme: &Theme, look: &Look) -> Self {
        let muted = theme.fg.alpha(FG_DIM_OPACITY * LIQUID_MUTED_OPACITY);
        Self {
            glass: theme.glass(),
            sheen: theme.fg.alpha(SHEEN_OPACITY),
            rim_lit: theme.fg.alpha(if look.rim { RIM_LIT_OPACITY } else { 0.0 }),
            liquid: mix(theme.secondary.alpha(LIQUID_OPACITY), muted, look.muted),
            shadow: theme.shadow(),
            place: NOWHERE,
        }
    }
}

fn params(look: &Look, motion: &LiquidMotion, colors: &Colors, scale: f32) -> [f32; SHADER_PARAMS] {
    let CapsuleBox { x, y, w, h, radius } = look.capsule;
    let rows: [[f32; 4]; 14] = [
        [x, y, w, h],
        [radius, f32::from(WALL), motion.level.value, motion.time],
        [motion.rise, look.swell, motion.amp, motion.tilt.value],
        [MENISCUS, MENISCUS_REACH, motion.fizz, SPECKS],
        [SPECK_RADIUS, SPECK_RADIUS_RANGE, SPECK_GLOW, SPECK_GLOW_MAX],
        [GLOW, GLOW_DEPTH, STREAK, STREAK_FADE],
        [STREAK_AT, STREAK_WIDTH, RIM_WIDTH, RIM_SHADE],
        [SHEEN_FADE, f32::from(SHADOW_BLUR), f32::from(SHADOW_OFFSET), scale],
        straight(colors.glass),
        rgba(colors.sheen),
        rgba(colors.rim_lit),
        rgba(colors.liquid),
        rgba(colors.shadow),
        colors.place,
    ];
    let mut params = [0.0; SHADER_PARAMS];
    for (slot, value) in params.iter_mut().zip(rows.into_iter().flatten()) {
        *slot = value;
    }
    params
}

fn straight(color: Hsla) -> [f32; 4] {
    let Rgba { r, g, b, a } = Rgba::from(color);
    [r, g, b, a]
}

fn rgba(color: Hsla) -> [f32; 4] {
    let Rgba { r, g, b, a } = Rgba::from(color);
    [r * a, g * a, b * a, a]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::capsule_box;

    #[test]
    fn every_param_has_its_slot() {
        assert_eq!(SHADER_PARAMS, 14 * 4);
        let look = Look { capsule: capsule_box(1.0, 0.0, 100.0, 300.0), swell: 1.0, muted: 0.0, rim: true };
        let motion = LiquidMotion { level: nova_look::motion::SpringState::at(0.5), ..LiquidMotion::default() };
        let colors = Colors {
            glass: gpui::black(),
            sheen: gpui::black(),
            rim_lit: gpui::black(),
            liquid: gpui::black(),
            shadow: gpui::black(),
            place: [0.9, 0.3, 0.1, 0.4],
        };
        let params = params(&look, &motion, &colors, 2.0);
        assert_eq!(params[6], 0.5, "the level");
        assert_eq!(params[31], 2.0, "the scale");
        assert_eq!(params[52..56], [0.9, 0.3, 0.1, 0.4], "its place on the screen");
    }

    #[test]
    fn the_shader_says_what_it_reads() {
        for function in ["fn shade(", "quad.params[13]"] {
            assert!(EVEN.contains(function) || DARKENED.contains(function), "{function}");
        }
        assert!(!DARKENED.contains("quad.params[14]"));
    }
}
