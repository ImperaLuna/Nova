use crate::tokens::COVER_LINGER;
use gpui::{DisplayId, Pixels, Size, WindowId};
use nova_look::Shape;
use std::time::Instant;

struct Cover {
    screen: DisplayId,
    window: WindowId,
    shapes: Vec<Shape>,
    gone: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Covers {
    list: Vec<Cover>,
}

impl Covers {
    pub fn set(&mut self, screen: DisplayId, window: WindowId, shapes: Vec<Shape>, now: Instant) -> bool {
        self.list.retain(|cover| cover.gone.is_none_or(|gone| now < gone + COVER_LINGER));
        let known = self.list.iter_mut().find(|cover| (cover.screen, cover.window) == (screen, window));
        match known {
            Some(cover) if shapes.is_empty() => cover.gone.replace(cover.gone.unwrap_or(now)).is_none(),
            Some(cover) => {
                cover.shapes = shapes;
                cover.gone.take().is_some()
            }
            None if shapes.is_empty() => false,
            None => {
                self.list.push(Cover { screen, window, shapes, gone: None });
                true
            }
        }
    }

    pub fn forget_closed(&mut self, open: &[WindowId]) {
        self.list.retain(|cover| open.contains(&cover.window));
    }

    pub fn shapes(&self, screen: DisplayId, now: Instant) -> Vec<Shape> {
        let seen = |cover: &&Cover| cover.gone.is_none_or(|gone| now < gone + COVER_LINGER);
        let here = self.list.iter().filter(|cover| cover.screen == screen).filter(seen);
        here.flat_map(|cover| cover.shapes.iter().copied()).collect()
    }

    pub fn any(&self, screen: DisplayId) -> bool {
        self.list.iter().any(|cover| cover.screen == screen && cover.gone.is_none())
    }

    pub fn hides(&self, screen: DisplayId, size: Size<Pixels>, now: Instant) -> bool {
        self.shapes(screen, now).iter().any(|shape| {
            let Shape { bounds, .. } = shape;
            bounds.size.width >= size.width && bounds.size.height >= size.height
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Bounds, point, px, size};

    fn here() -> DisplayId {
        DisplayId::new(1)
    }

    fn popup(height: f32) -> Vec<Shape> {
        vec![Shape::new(Bounds::new(point(px(1500.0), px(50.0)), size(px(360.0), px(height))), px(20.0))]
    }

    #[test]
    fn only_coming_and_going_is_news_and_a_shape_that_moves_is_not() {
        let (now, window) = (Instant::now(), WindowId::from(1));
        let mut covers = Covers::default();
        assert!(!covers.set(here(), window, Vec::new(), now), "it never showed");
        assert!(covers.set(here(), window, popup(80.0), now));
        assert!(!covers.set(here(), window, popup(90.0), now));
        assert_eq!(covers.shapes(here(), now), popup(90.0));
        assert!(covers.shapes(DisplayId::new(2), now).is_empty());
        assert!(covers.set(here(), window, Vec::new(), now));
        assert!(!covers.any(here()));
    }

    #[test]
    fn what_just_went_still_counts_while_its_last_frame_may_be_on_the_screen() {
        let (now, window) = (Instant::now(), WindowId::from(1));
        let mut covers = Covers::default();
        covers.set(here(), window, popup(80.0), now);
        covers.set(here(), window, Vec::new(), now);
        assert_eq!(covers.shapes(here(), now), popup(80.0));
        assert!(!covers.set(here(), window, Vec::new(), now + COVER_LINGER / 2));
        assert!(covers.shapes(here(), now + COVER_LINGER).is_empty());
        assert!(covers.set(here(), window, popup(80.0), now + COVER_LINGER * 2));
    }

    #[test]
    fn the_picker_hides_the_screen_and_a_closed_window_nothing() {
        let (now, window) = (Instant::now(), WindowId::from(1));
        let screen = size(px(1920.0), px(1080.0));
        let mut covers = Covers::default();
        covers.set(here(), window, popup(80.0), now);
        assert!(!covers.hides(here(), screen, now));
        let whole = vec![Shape::new(Bounds::new(point(px(0.0), px(0.0)), screen), px(0.0))];
        covers.set(here(), window, whole, now);
        assert!(covers.hides(here(), screen, now));
        covers.forget_closed(&[]);
        assert!(!covers.any(here()));
    }
}
