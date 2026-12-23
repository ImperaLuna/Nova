use crate::tokens::{BAR_GAP, BAR_HEIGHT, GAP};
use gpui::{Bounds, Pixels, Point, RenderImage, Size};
use image::{Frame, RgbaImage};
use std::sync::Arc;

pub const DARKNESS_SHADER: &str = include_str!("darkness.wgsl");

#[derive(Clone)]
pub struct Backdrop {
    picture: Arc<RenderImage>,
    turned: f32,
    screen: Size<Pixels>,
    origin: Point<Pixels>,
    bar_rows: usize,
}

impl Backdrop {
    pub fn new(picture: Arc<RenderImage>, turned: f32, screen: Size<Pixels>, bar_rows: usize) -> Self {
        Self { picture, turned, screen, origin: Point::default(), bar_rows }
    }

    pub fn seen_from(mut self, origin: Point<Pixels>) -> Self {
        self.origin = origin;
        self
    }

    pub fn picture(&self) -> &Arc<RenderImage> {
        &self.picture
    }

    pub fn turned(&self) -> f32 {
        self.turned
    }

    pub(crate) fn past_bar(&self) -> [[f32; 4]; 2] {
        let edge = BAR_GAP + BAR_HEIGHT;
        let middle = |row: f32| (row + 0.5) / self.picture.size(0).height.0 as f32;
        let first_below = self.bar_rows as f32;
        [
            [
                self.turned,
                edge / self.screen.height,
                (edge + GAP) / self.screen.height,
                middle((first_below - 1.0).max(0.0)),
            ],
            [middle(first_below), 0.0, 0.0, 0.0],
        ]
    }

    pub fn place(&self, bounds: Bounds<Pixels>) -> [f32; 4] {
        [
            (bounds.origin.x + self.origin.x) / self.screen.width,
            (bounds.origin.y + self.origin.y) / self.screen.height,
            bounds.size.width / self.screen.width,
            bounds.size.height / self.screen.height,
        ]
    }
}

pub fn darkness_picture(before: &[u8], after: &[u8], columns: u32) -> Option<Arc<RenderImage>> {
    let rows = u32::try_from(after.len()).ok()?.checked_div(columns)?;
    let pixels = before.iter().zip(after).flat_map(|(before, after)| [0, *after, *before, u8::MAX]).collect();
    let picture = RgbaImage::from_raw(columns, rows, pixels)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(picture)])))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn a_window_in_the_corner_looks_at_its_own_part_of_the_screen() {
        let picture = darkness_picture(&[90; 4], &[230; 4], 2).unwrap();
        let backdrop =
            Backdrop::new(picture, 1.0, size(px(2000.0), px(1000.0)), 1).seen_from(point(px(1600.0), px(0.0)));
        let bounds = Bounds { origin: point(px(100.0), px(50.0)), size: size(px(200.0), px(500.0)) };
        assert_eq!(backdrop.place(bounds), [0.85, 0.05, 0.1, 0.5]);
    }

    #[test]
    fn the_darkness_steps_from_the_bar_s_last_row_to_the_next_right_below_the_bar() {
        let picture = darkness_picture(&[90; 20], &[230; 20], 2).unwrap();
        let backdrop = Backdrop::new(picture, 0.5, size(px(2000.0), px(400.0)), 2);
        assert_eq!(backdrop.past_bar(), [[0.5, 0.1, 0.12, 0.15], [0.25, 0.0, 0.0, 0.0]]);
    }

    #[test]
    fn the_picture_carries_both_darknesses_a_spot_in_gpui_s_byte_order() {
        let picture = darkness_picture(&[1, 2, 3, 4], &[5, 6, 7, 8], 2).unwrap();
        assert_eq!(picture.as_bytes(0).unwrap()[..8], [0, 5, 1, 255, 0, 6, 2, 255]);
        assert!(darkness_picture(&[], &[], 0).is_none());
    }
}
