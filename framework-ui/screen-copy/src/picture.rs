use std::ops::Range;

pub const COLUMNS: usize = 64;
pub const ROWS: usize = 36;

pub type Pixel = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spot {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SmallCopy {
    pixels: Vec<Pixel>,
}

impl SmallCopy {
    pub(crate) fn from_rgba(bytes: &[u8]) -> Option<Self> {
        let pixels: Vec<Pixel> =
            bytes.as_chunks().0.iter().map(|[red, green, blue, _]| [*red, *green, *blue]).collect();
        (pixels.len() == COLUMNS * ROWS).then_some(Self { pixels })
    }

    pub fn filled(pixel: impl Fn(usize, usize) -> Pixel) -> Self {
        let pixels = (0..ROWS).flat_map(|row| (0..COLUMNS).map(move |column| (column, row)));
        Self { pixels: pixels.map(|(column, row)| pixel(column, row)).collect() }
    }

    pub fn pixels(&self) -> &[Pixel] {
        &self.pixels
    }

    pub fn keep(&mut self, earlier: &Self, spots: &[Spot]) {
        for (index, covered) in covered(spots).into_iter().enumerate() {
            if covered {
                self.pixels[index] = earlier.pixels[index];
            }
        }
    }

    pub fn paint_out(&mut self, spots: &[Spot]) {
        let covered = covered(spots);
        for (row, covered) in covered.as_chunks::<COLUMNS>().0.iter().enumerate().rev() {
            self.paint_out_row(row, covered);
        }
    }

    fn paint_out_row(&mut self, row: usize, covered: &[bool]) {
        let start = row * COLUMNS;
        if covered.iter().all(|covered| *covered) {
            if row + 1 < ROWS {
                self.pixels.copy_within(start + COLUMNS..start + 2 * COLUMNS, start);
            }
            return;
        }
        let seen: Vec<usize> = (0..COLUMNS).filter(|column| !covered[*column]).collect();
        for column in (0..COLUMNS).filter(|column| covered[*column]) {
            let after = seen.partition_point(|seen| *seen < column);
            let left = after.checked_sub(1).and_then(|before| seen.get(before));
            self.pixels[start + column] = match (left, seen.get(after)) {
                (Some(&left), Some(&right)) => {
                    let way = (column - left) as f32 / (right - left) as f32;
                    blend(self.pixels[start + left], self.pixels[start + right], way)
                }
                (Some(&only), None) | (None, Some(&only)) => self.pixels[start + only],
                (None, None) => continue,
            };
        }
    }
}

fn covered(spots: &[Spot]) -> Vec<bool> {
    let mut covered = vec![false; COLUMNS * ROWS];
    for spot in spots {
        for row in touched(spot.top, spot.bottom, ROWS) {
            for column in touched(spot.left, spot.right, COLUMNS) {
                covered[row * COLUMNS + column] = true;
            }
        }
    }
    covered
}

fn touched(from: f32, to: f32, count: usize) -> Range<usize> {
    if to <= from {
        return 0..0;
    }
    let scaled = |place: f32| place.clamp(0.0, 1.0) * count as f32;
    scaled(from).floor() as usize..(scaled(to).ceil() as usize).min(count)
}

fn blend(from: Pixel, to: Pixel, way: f32) -> Pixel {
    std::array::from_fn(|channel| {
        let (from, to) = (f32::from(from[channel]), f32::from(to[channel]));
        (from + (to - from) * way).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Pixel = [255; 3];
    const DARK: Pixel = [30, 31, 36];
    const PILL: Pixel = [90; 3];

    fn at(copy: &SmallCopy, column: usize, row: usize) -> Pixel {
        copy.pixels()[row * COLUMNS + column]
    }

    fn columns(range: Range<usize>, rows: Range<usize>) -> Spot {
        Spot {
            left: range.start as f32 / COLUMNS as f32,
            right: range.end as f32 / COLUMNS as f32,
            top: rows.start as f32 / ROWS as f32,
            bottom: rows.end as f32 / ROWS as f32,
        }
    }

    #[test]
    fn a_pill_is_painted_out_with_what_is_beside_it_not_what_is_below() {
        let mut copy = SmallCopy::filled(|column, row| match (column, row) {
            (20..30, 0) => PILL,
            (_, 0) => WHITE,
            _ => DARK,
        });
        copy.paint_out(&[columns(20..30, 0..1)]);
        assert!((0..COLUMNS).all(|column| at(&copy, column, 0) == WHITE));
        assert!((0..COLUMNS).all(|column| at(&copy, column, 1) == DARK));
    }

    #[test]
    fn between_two_sides_it_runs_from_one_to_the_other() {
        let mut copy = SmallCopy::filled(|column, _| if column < 32 { WHITE } else { [0; 3] });
        copy.paint_out(&[columns(30..34, 0..1)]);
        let row: Vec<u8> = (29..35).map(|column| at(&copy, column, 0)[0]).collect();
        assert_eq!(row, [255, 204, 153, 102, 51, 0]);
        assert_eq!(at(&copy, 33, 1), [0; 3], "the rows it isn't on stay");
    }

    #[test]
    fn a_row_all_covered_takes_the_one_below() {
        let mut copy = SmallCopy::filled(|_, row| if row < 2 { PILL } else { DARK });
        copy.paint_out(&[columns(0..COLUMNS, 0..2)]);
        assert_eq!((at(&copy, 5, 0), at(&copy, 5, 1)), (DARK, DARK));
        copy.paint_out(&[columns(0..COLUMNS, 0..ROWS)]);
        assert_eq!(at(&copy, 5, 5), DARK, "nothing to take from: it stays");
    }

    #[test]
    fn a_spot_at_the_edge_takes_its_one_side_and_one_off_the_screen_nothing() {
        let mut copy = SmallCopy::filled(|column, _| if column < 4 { PILL } else { WHITE });
        copy.paint_out(&[Spot { left: -0.1, top: -0.2, right: 3.5 / COLUMNS as f32, bottom: 0.01 }]);
        assert_eq!(at(&copy, 0, 0), WHITE);
        assert_eq!(at(&copy, 0, 1), PILL);
        let before = copy.clone();
        copy.paint_out(&[Spot { left: 0.5, top: 0.5, right: 0.5, bottom: 0.6 }]);
        assert!(copy == before);
    }

    #[test]
    fn under_a_pop_up_it_keeps_what_was_there_before_it_and_takes_the_rest() {
        let earlier = SmallCopy::filled(|_, _| WHITE);
        let mut copy = SmallCopy::filled(|column, row| if column >= 50 && row < 5 { PILL } else { DARK });
        copy.keep(&earlier, &[columns(50..COLUMNS, 0..5)]);
        assert_eq!(
            [at(&copy, 50, 4), at(&copy, 63, 0), at(&copy, 49, 4), at(&copy, 50, 5)],
            [WHITE, WHITE, DARK, DARK]
        );
    }

    #[test]
    fn only_a_picture_of_the_right_size_is_taken() {
        assert!(SmallCopy::from_rgba(&[0; 4 * COLUMNS * ROWS]).is_some());
        assert!(SmallCopy::from_rgba(&[0; 4]).is_none());
    }
}
