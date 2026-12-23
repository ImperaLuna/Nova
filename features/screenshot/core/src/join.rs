use crate::{Image, RGB};
use nova_screenshot_api::{CaptureRegion, PlacedFrame};
use std::ops::Range;

const MOST_PIXELS: u64 = 1 << 27;
const WHOLE: u32 = 1 << 8;
const HALF_SQUARED: u32 = WHOLE * WHOLE / 2;

impl Image {
    pub fn black(region: &CaptureRegion) -> Result<Self, String> {
        let CaptureRegion { width, height, .. } = *region;
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > MOST_PIXELS {
            return Err(format!("can't save a {width}x{height} region"));
        }
        Ok(Self { width, height, rgb: vec![0; pixels as usize * RGB] })
    }

    pub fn draw(&mut self, frame: &Self, placed: &PlacedFrame) -> bool {
        let columns = covered(placed.x, placed.width, self.width);
        let rows = covered(placed.y, placed.height, self.height);
        if columns.is_empty() || rows.is_empty() || frame.rgb.is_empty() {
            return false;
        }
        if (placed.width, placed.height) == (frame.width, frame.height) {
            self.copy(frame, placed, &columns, &rows);
        } else {
            self.scale(frame, placed, &columns, &rows);
        }
        true
    }

    fn copy(&mut self, frame: &Self, placed: &PlacedFrame, columns: &Range<u32>, rows: &Range<u32>) {
        let from_column = on_frame(columns.start, placed.x);
        for row in rows.clone() {
            let from = frame.at(from_column, on_frame(row, placed.y));
            let cells = self.row(columns, row);
            cells.copy_from_slice(&frame.rgb[from..from + cells.len()]);
        }
    }

    fn scale(&mut self, frame: &Self, placed: &PlacedFrame, columns: &Range<u32>, rows: &Range<u32>) {
        let across: Vec<Between> =
            columns.clone().map(|x| Between::of(on_frame(x, placed.x), placed.width, frame.width)).collect();
        for row in rows.clone() {
            let down = Between::of(on_frame(row, placed.y), placed.height, frame.height);
            for (pixel, across) in self.row(columns, row).as_chunks_mut::<RGB>().0.iter_mut().zip(&across) {
                let corner = |x: usize, y: usize| &frame.rgb[frame.at(x, y)..][..RGB];
                let (top_left, top_right) = (corner(across.near, down.near), corner(across.far, down.near));
                let (low_left, low_right) = (corner(across.near, down.far), corner(across.far, down.far));
                for (channel, value) in pixel.iter_mut().enumerate() {
                    let top = across.mix(top_left[channel].into(), top_right[channel].into());
                    let low = across.mix(low_left[channel].into(), low_right[channel].into());
                    *value = ((down.mix(top, low) + HALF_SQUARED) / (WHOLE * WHOLE)) as u8;
                }
            }
        }
    }

    fn at(&self, x: usize, y: usize) -> usize {
        (y * self.width as usize + x) * RGB
    }

    fn row(&mut self, columns: &Range<u32>, row: u32) -> &mut [u8] {
        let start = self.at(columns.start as usize, row as usize);
        &mut self.rgb[start..start + columns.len() * RGB]
    }
}

fn covered(start: i32, length: u32, room: u32) -> Range<u32> {
    let edge = |at: i64| at.clamp(0, room.into()) as u32;
    edge(start.into())..edge(i64::from(start) + i64::from(length))
}

fn on_frame(at: u32, start: i32) -> usize {
    (i64::from(at) - i64::from(start)) as usize
}

struct Between {
    near: usize,
    far: usize,
    towards_far: u32,
}

impl Between {
    fn of(at: usize, length: u32, frame: u32) -> Self {
        let last = frame as usize - 1;
        let place = (at as f64 + 0.5) * f64::from(frame) / f64::from(length) - 0.5;
        let place = place.clamp(0.0, last as f64);
        let near = place as usize;
        let towards_far = ((place - near as f64) * f64::from(WHOLE)).round() as u32;
        Self { near, far: (near + 1).min(last), towards_far }
    }

    fn mix(&self, near: u32, far: u32) -> u32 {
        near * (WHOLE - self.towards_far) + far * self.towards_far
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; RGB]) -> Image {
        let rgb = (0..height).flat_map(|y| (0..width).map(move |x| (x, y))).flat_map(|(x, y)| pixel(x, y)).collect();
        Image { width, height, rgb }
    }

    fn placed(x: i32, y: i32, width: u32, height: u32) -> PlacedFrame {
        PlacedFrame { output: "DP-1".into(), x, y, width, height }
    }

    fn black(width: u32, height: u32) -> Image {
        Image::black(&CaptureRegion { width, height, frames: Vec::new() }).unwrap()
    }

    fn pixel(image: &Image, x: usize, y: usize) -> [u8; RGB] {
        image.rgb[image.at(x, y)..][..RGB].try_into().unwrap()
    }

    #[test]
    fn a_frame_at_its_own_size_is_copied_pixel_by_pixel() {
        let frame = image(8, 6, |x, y| [x as u8 * 30, y as u8 * 40, 7]);
        let mut saved = black(3, 2);
        assert!(saved.draw(&frame, &placed(-2, -1, 8, 6)));
        assert_eq!(saved.rgb, image(3, 2, |x, y| [(x + 2) as u8 * 30, (y + 1) as u8 * 40, 7]).rgb);
    }

    #[test]
    fn a_low_density_screen_beside_a_dense_one_is_scaled_up_and_lines_up() {
        let color = |x: u32, y: u32, scale: f32| {
            let on_layout = |at: u32| (at as f32 + 0.5) / scale;
            [(on_layout(x) * 2.0).round() as u8, (on_layout(y) * 2.0).round() as u8, 1]
        };
        let left = image(40, 40, |x, y| color(x, y, 1.0));
        let right = image(50, 60, |x, y| color(x + 50, y, 1.25));
        let mut saved = black(60, 60);
        assert!(saved.draw(&left, &placed(-20, 0, 50, 50)));
        assert!(saved.draw(&right, &placed(30, 0, 50, 60)));
        for y in 1..49 {
            for x in 0..60 {
                let (wanted, got) = (color(x + 20, y, 1.25), pixel(&saved, x as usize, y as usize));
                let off = wanted.iter().zip(got).map(|(a, b)| a.abs_diff(b)).max().unwrap();
                assert!(off <= 1, "{x},{y}: {got:?}, wanted {wanted:?}");
            }
        }
        assert_eq!(pixel(&saved, 29, 55), [0; RGB], "under the shorter screen");
        assert_ne!(pixel(&saved, 30, 55), [0; RGB]);
    }

    #[test]
    fn an_even_color_stays_the_same_when_scaled() {
        let frame = image(4, 4, |_, _| [255, 128, 1]);
        let mut saved = black(5, 5);
        assert!(saved.draw(&frame, &placed(0, 0, 5, 5)));
        assert!(saved.rgb.chunks(RGB).all(|pixel| pixel == [255, 128, 1]));
    }

    #[test]
    fn frames_off_the_image_draw_nothing_and_odd_sizes_are_refused() {
        let frame = image(4, 4, |_, _| [9; RGB]);
        let mut saved = black(4, 4);
        for (x, y) in [(4, 0), (-4, 0), (0, 4), (0, -4), (i32::MAX, i32::MIN)] {
            assert!(!saved.draw(&frame, &placed(x, y, 4, 4)));
        }
        assert!(!saved.draw(&frame, &placed(0, 0, 0, 4)));
        assert!(
            saved.draw(&frame, &placed(-2_000_000_000, 0, u32::MAX, 4)),
            "a huge frame is only read where it shows"
        );
        for (width, height) in [(0, 5), (5, 0), (u32::MAX, u32::MAX)] {
            assert!(Image::black(&CaptureRegion { width, height, frames: Vec::new() }).is_err());
        }
    }
}
