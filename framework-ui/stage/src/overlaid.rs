use crate::covers::Covers;
use crate::darkness::Darkness;
use crate::screens::Screen;
use crate::stage;
use gpui::{App, Bounds, DisplayId, Pixels, Point, Size, Window, layer_shell::Anchor, point, px};
use nova_look::{Backdrop, Shape, set_blur_region};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

#[derive(Default)]
pub(crate) struct Shades {
    of: Vec<(DisplayId, Rc<RefCell<Darkness>>)>,
}

impl Shades {
    pub fn add(&mut self, screen: DisplayId, darkness: Rc<RefCell<Darkness>>) {
        self.remove(screen);
        self.of.push((screen, darkness));
    }

    pub fn remove(&mut self, screen: DisplayId) {
        self.of.retain(|(on, _)| *on != screen);
    }

    fn get(&self, screen: DisplayId) -> Option<Rc<RefCell<Darkness>>> {
        self.of.iter().find(|(on, _)| *on == screen).map(|(_, darkness)| darkness.clone())
    }
}

fn origin(anchor: Anchor, screen: Size<Pixels>, window: Size<Pixels>) -> Point<Pixels> {
    let along = |start: Anchor, end: Anchor, room: Pixels| match (anchor.contains(start), anchor.contains(end)) {
        (true, false) => px(0.0),
        (false, true) => room,
        _ => room / 2.0,
    };
    point(
        along(Anchor::LEFT, Anchor::RIGHT, screen.width - window.width),
        along(Anchor::TOP, Anchor::BOTTOM, screen.height - window.height),
    )
}

pub(crate) fn behind(screen: &Screen, anchor: Anchor, window: &mut Window, cx: &mut App) -> Option<Backdrop> {
    let darkness = stage::shades(cx)?.read(cx).get(screen.id)?;
    let now = Instant::now();
    let behind = darkness.borrow_mut().behind(screen.size, now, window, cx)?;
    if darkness.borrow().turning(now) {
        window.request_animation_frame();
    }
    Some(behind.seen_from(origin(anchor, screen.size, window.viewport_size())))
}

pub(crate) fn draw_glass(screen: &Screen, anchor: Anchor, shapes: &[Shape], window: &Window, cx: &mut App) {
    set_blur_region(window, shapes);
    let origin = origin(anchor, screen.size, window.viewport_size());
    let on_screen = |shape: &Shape| {
        Shape::new(Bounds { origin: shape.bounds.origin + origin, size: shape.bounds.size }, shape.radius)
    };
    cover(screen, shapes.iter().map(on_screen).collect(), window, cx);
}

pub(crate) fn cover(screen: &Screen, shapes: Vec<Shape>, window: &Window, cx: &mut App) {
    let Some(covers) = stage::covers(cx) else { return };
    let window = window.window_handle().window_id();
    covers.update(cx, |covers: &mut Covers, cx| {
        if covers.set(screen.id, window, shapes, Instant::now()) {
            cx.notify();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn a_window_s_place_follows_from_the_edges_it_holds_on_to() {
        let (screen, window) = (size(px(1920.0), px(1080.0)), size(px(320.0), px(80.0)));
        let at = |anchor| origin(anchor, screen, window);
        assert_eq!(at(Anchor::TOP | Anchor::RIGHT), point(px(1600.0), px(0.0)));
        assert_eq!(at(Anchor::BOTTOM | Anchor::RIGHT), point(px(1600.0), px(1000.0)));
        assert_eq!(at(Anchor::RIGHT), point(px(1600.0), px(500.0)));
        assert_eq!(at(Anchor::TOP | Anchor::LEFT), point(px(0.0), px(0.0)));
    }
}
