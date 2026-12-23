use crate::backdrop::Backdrop;
use crate::shape::Shape;
use crate::spinner::arc;
use crate::tokens::GLASS_EDGE_WIDTH;
use crate::{Theme, params};
use gpui::{
    App, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Point, RenderOnce, SHADER_PARAMS, Styled, Window, canvas,
    point, px, size,
};
use std::f32::consts::FRAC_PI_2;

const TINT_SHADER: &str = concat!(include_str!("darkness.wgsl"), include_str!("fillet_tint.wgsl"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilletSide {
    Above,
    Below,
}

#[derive(Clone, IntoElement)]
pub struct Fillet {
    side: FilletSide,
    behind: Option<Backdrop>,
}

impl Fillet {
    pub fn new(side: FilletSide) -> Self {
        Self { side, behind: None }
    }

    pub fn over(mut self, behind: Option<Backdrop>) -> Self {
        self.behind = behind;
        self
    }

    pub fn shapes(side: FilletSide, bounds: Bounds<Pixels>) -> Vec<Shape> {
        let left = f32::from(bounds.left()).round();
        let right = f32::from(bounds.right()).round();
        let top = f32::from(bounds.top()).round();
        let height = f32::from(bounds.bottom()).round() - top;
        let radius = right - left;
        let mut shapes: Vec<Shape> = Vec::new();
        let mut row = 0.0;
        while row < height {
            let inset = cut(side, radius, row);
            let mut band_end = row + 1.0;
            while band_end < height && cut(side, radius, band_end) == inset {
                band_end += 1.0;
            }
            let width = radius - inset;
            if width > 0.0 {
                let band = Bounds {
                    origin: point(px(left + inset), px(top + row)),
                    size: size(px(width), px(band_end - row)),
                };
                shapes.push(Shape::new(band, px(0.0)));
            }
            row = band_end;
        }
        shapes
    }
}

fn cut(side: FilletSide, radius: f32, row: f32) -> f32 {
    let middle = row + 0.5;
    let off_centre = match side {
        FilletSide::Above => middle,
        FilletSide::Below => radius - middle,
    };
    if off_centre >= radius {
        return 0.0;
    }
    (radius * radius - off_centre * off_centre).max(0.0).sqrt().round()
}

fn curve(side: FilletSide, bounds: Bounds<Pixels>) -> Vec<Point<Pixels>> {
    let radius = bounds.size.width;
    match side {
        FilletSide::Above => arc(bounds.origin, radius, 0.0, FRAC_PI_2),
        FilletSide::Below => arc(point(bounds.left(), bounds.bottom()), radius, 0.0, -FRAC_PI_2),
    }
}

fn fill(side: FilletSide, bounds: Bounds<Pixels>, curve: &[Point<Pixels>], tint: Hsla, window: &mut Window) {
    let corner = match side {
        FilletSide::Above => [point(bounds.left(), bounds.bottom()), bounds.bottom_right()],
        FilletSide::Below => [bounds.origin, bounds.top_right()],
    };
    let mut fill = PathBuilder::fill();
    fill.add_polygon(&[&corner[..], curve].concat(), true);
    if let Ok(path) = fill.build() {
        window.paint_path(path, tint);
    }
}

fn tint_params(
    side: FilletSide,
    bounds: Bounds<Pixels>,
    tint: Hsla,
    behind: &Backdrop,
    scale: f32,
) -> [f32; SHADER_PARAMS] {
    let radius = f32::from(bounds.size.width) * scale;
    let middle_y = match side {
        FilletSide::Above => 0.0,
        FilletSide::Below => radius,
    };
    params::rows([[0.0, middle_y, radius, behind.turned()], params::color(tint), behind.place(bounds)])
}

impl RenderOnce for Fillet {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        let (tint, outline) = (theme.glass(), theme.glass_outline());
        let Self { side, behind } = self;
        canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, _| {
                if bounds.size.width <= px(0.0) {
                    return;
                }
                let curve = curve(side, bounds);
                let tinted = behind.as_ref().is_some_and(|behind| {
                    let params = tint_params(side, bounds, tint, behind, window.scale_factor());
                    window.paint_shader_image(bounds, TINT_SHADER, params, behind.picture()).is_ok()
                });
                if !tinted {
                    fill(side, bounds, &curve, tint, window);
                }
                let mut line = PathBuilder::stroke(GLASS_EDGE_WIDTH);
                line.add_polygon(&curve, false);
                if let Ok(path) = line.build() {
                    window.paint_path(path, outline);
                }
            },
        )
        .size_full()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f32, y: f32, side: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(side), px(side)) }
    }

    fn covered(shapes: &[Shape], x: f32, y: f32) -> bool {
        shapes.iter().any(|shape| shape.bounds.contains(&point(px(x + 0.5), px(y + 0.5))))
    }

    #[test]
    fn above_it_fills_the_corner_by_the_glass_and_the_edge() {
        let shapes = Fillet::shapes(FilletSide::Above, square(100.0, 50.0, 22.0));
        assert!(covered(&shapes, 121.0, 71.0), "where the glass meets the edge");
        assert!(covered(&shapes, 121.0, 56.0), "up along the edge");
        assert!(covered(&shapes, 106.0, 71.0), "along the glass's top");
        assert!(!covered(&shapes, 100.0, 50.0), "the cut-out corner");
        assert!(!covered(&shapes, 108.0, 60.0), "inside the curve");
    }

    #[test]
    fn below_it_is_the_same_turned_over() {
        let above = Fillet::shapes(FilletSide::Above, square(0.0, 0.0, 22.0));
        let below = Fillet::shapes(FilletSide::Below, square(0.0, 0.0, 22.0));
        for y in 0..22 {
            for x in 0..22 {
                let (x, y) = (x as f32, y as f32);
                assert_eq!(covered(&above, x, y), covered(&below, x, 21.0 - y), "({x}, {y})");
            }
        }
    }

    #[test]
    fn each_row_reaches_from_the_curve_to_the_edge_and_matching_rows_are_one_shape() {
        let shapes = Fillet::shapes(FilletSide::Above, square(0.0, 0.0, 22.0));
        let widths: Vec<f32> = shapes.iter().map(|shape| f32::from(shape.bounds.size.width)).collect();
        assert!(widths.windows(2).all(|pair| pair[0] < pair[1]), "it widens row by row: {widths:?}");
        assert!(shapes.iter().all(|shape| f32::from(shape.bounds.right()) == 22.0), "each reaches the edge");
        for shape in &shapes {
            let (top, bottom) = (f32::from(shape.bounds.top()), f32::from(shape.bounds.bottom()));
            assert_eq!(bottom - top, f32::from(shape.bounds.size.height));
        }
        let rows: Vec<f32> = shapes.iter().map(|shape| f32::from(shape.bounds.top())).collect();
        assert!(rows.windows(2).all(|pair| pair[0] < pair[1]), "in order, none twice: {rows:?}");
        assert!(Fillet::shapes(FilletSide::Above, square(0.0, 0.0, 0.0)).is_empty());
    }
}
