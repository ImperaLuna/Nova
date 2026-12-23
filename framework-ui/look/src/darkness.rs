use crate::Theme;
use crate::tokens::{GLASS_CONTRAST, GLASS_OPACITY, GLASS_OPACITY_LEAST, GLASS_OPACITY_MOST};
use gpui::{Hsla, Rgba};

const CHANNEL_MAX: f32 = 255.0;
const LUMINANCE_WEIGHTS: [f32; 3] = [0.2126, 0.7152, 0.0722];
const CONTRAST_FLARE: f32 = 0.05;
const LINEAR_BELOW: f32 = 0.04045;

type Rgb = [f32; 3];

fn rgb(color: Hsla) -> Rgb {
    let Rgba { r, g, b, .. } = Rgba::from(color);
    [r, g, b]
}

fn luminance(color: Rgb) -> f32 {
    let linear = |channel: f32| {
        if channel <= LINEAR_BELOW { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
    };
    color.into_iter().zip(LUMINANCE_WEIGHTS).map(|(channel, weight)| linear(channel) * weight).sum()
}

fn contrast(one: f32, other: f32) -> f32 {
    (one.max(other) + CONTRAST_FLARE) / (one.min(other) + CONTRAST_FLARE)
}

fn step(opacity: f32) -> u8 {
    (opacity * CHANNEL_MAX).round() as u8
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint {
    tint: Rgb,
    ink: f32,
}

impl Tint {
    pub fn new(tint: Hsla, ink: Hsla) -> Self {
        Self { tint: rgb(tint), ink: luminance(rgb(ink)) }
    }

    pub fn of(theme: &Theme) -> Self {
        Self::new(theme.glass_tint, theme.fg)
    }

    pub fn resting() -> u8 {
        step(GLASS_OPACITY)
    }

    pub fn over(&self, behind: [u8; 3]) -> u8 {
        let behind = behind.map(|channel| f32::from(channel) / CHANNEL_MAX);
        let readable = |opacity: &u8| {
            let opacity = f32::from(*opacity) / CHANNEL_MAX;
            let seen = std::array::from_fn(|channel| {
                let (behind, tint): (f32, f32) = (behind[channel], self.tint[channel]);
                behind + (tint - behind) * opacity
            });
            contrast(self.ink, luminance(seen)) >= GLASS_CONTRAST
        };
        let most = step(GLASS_OPACITY_MOST);
        (step(GLASS_OPACITY_LEAST)..most).find(readable).unwrap_or(most)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{black, white};

    const CREAM: Rgb = [1.0, 246.0 / 255.0, 235.0 / 255.0];
    const SMOKE: Rgb = [10.0 / 255.0, 8.0 / 255.0, 7.0 / 255.0];

    fn smoked() -> Tint {
        Tint { tint: SMOKE, ink: luminance(CREAM) }
    }

    fn contrast_over(tint: &Tint, behind: [u8; 3], opacity: u8) -> f32 {
        let opacity = f32::from(opacity) / CHANNEL_MAX;
        let seen = std::array::from_fn(|channel| {
            let behind = f32::from(behind[channel]) / CHANNEL_MAX;
            behind + (tint.tint[channel] - behind) * opacity
        });
        contrast(tint.ink, luminance(seen))
    }

    #[test]
    fn text_stays_readable_over_anything_with_the_least_tint_that_does_it() {
        let tint = smoked();
        for grey in 0..=255 {
            let opacity = tint.over([grey; 3]);
            assert!(contrast_over(&tint, [grey; 3], opacity) >= GLASS_CONTRAST, "over grey {grey}");
            if opacity > step(GLASS_OPACITY_LEAST) {
                assert!(contrast_over(&tint, [grey; 3], opacity - 1) < GLASS_CONTRAST, "more than grey {grey} needs");
            }
        }
    }

    #[test]
    fn it_is_clearer_over_a_dark_window_and_darker_over_a_white_page_than_at_rest() {
        let tint = smoked();
        assert_eq!(tint.over([30, 31, 36]), step(GLASS_OPACITY_LEAST));
        assert!(tint.over([255; 3]) > Tint::resting());
        assert!(contrast_over(&tint, [255; 3], Tint::resting()) < 4.6, "what it is for");
    }

    #[test]
    fn a_light_theme_s_dark_ink_works_the_other_way_round() {
        let paper = Tint::new(white(), black());
        assert_eq!(paper.over([255; 3]), step(GLASS_OPACITY_LEAST));
        assert!(paper.over([0; 3]) > step(GLASS_OPACITY_LEAST));
        assert!(contrast_over(&paper, [0; 3], paper.over([0; 3])) >= GLASS_CONTRAST);
    }

    #[test]
    fn ink_that_can_t_reach_the_contrast_gets_the_most_tint() {
        let same = Tint { tint: SMOKE, ink: luminance(SMOKE) };
        assert_eq!(same.over([128; 3]), step(GLASS_OPACITY_MOST));
    }
}
