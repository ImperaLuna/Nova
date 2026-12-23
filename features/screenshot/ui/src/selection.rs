use crate::pick::{clip, is_click, keep_on, part_on, region, screen_at};
use crate::tokens::MIN_DRAG;
use gpui::{Bounds, DisplayId, Pixels, Point, bounds};
use nova_screenshot_api::CaptureMode;
use nova_stage::Screen;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Shot,
    Video,
}

#[derive(Debug, Clone, PartialEq)]
struct Drag {
    from: Point<Pixels>,
    to: Point<Pixels>,
    screen: Screen,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Selection {
    drag: Option<Drag>,
    held: bool,
    pointer: Option<DisplayId>,
    recorded: Option<(DisplayId, Bounds<Pixels>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Picked {
    Region(Bounds<Pixels>),
    Screen(Screen),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnScreen {
    pub part: Option<Bounds<Pixels>>,
    pub label: Option<(Bounds<Pixels>, Bounds<Pixels>)>,
    pub ready: Option<Bounds<Pixels>>,
    pub recorded: Option<Bounds<Pixels>>,
    pub pointer: bool,
}

impl Selection {
    pub fn press(&mut self, at: Point<Pixels>, mode: CaptureMode, screens: &[Screen]) {
        let Some(screen) = under(at, screens) else { return };
        self.held = true;
        self.pointer = Some(screen.id);
        if mode == CaptureMode::Region {
            self.drag = Some(Drag { from: at, to: at, screen: screen.clone() });
        }
    }

    pub fn follow(&mut self, at: Point<Pixels>, kind: Kind, screens: &[Screen]) {
        self.pointer = under(at, screens).map(|screen| screen.id);
        if let Some(drag) = self.drag.as_mut().filter(|_| self.held) {
            drag.to = match kind {
                Kind::Shot => at,
                Kind::Video => keep_on(at, on_layout(&drag.screen)),
            };
        }
    }

    pub fn release(&mut self, mode: CaptureMode, kind: Kind, screens: &[Screen]) -> Option<Picked> {
        if !std::mem::take(&mut self.held) {
            return None;
        }
        if mode == CaptureMode::Screen {
            let pointer = self.pointer?;
            return screens.iter().find(|screen| screen.id == pointer).cloned().map(Picked::Screen);
        }
        let picked = self.region().filter(|region| !is_click(*region, MIN_DRAG));
        if picked.is_none() || kind == Kind::Shot {
            self.drag = None;
        }
        picked.filter(|_| kind == Kind::Shot).map(Picked::Region)
    }

    pub fn let_go(&mut self) {
        self.held = false;
    }

    pub fn drop_region(&mut self) {
        self.held = false;
        self.drag = None;
    }

    pub fn record(&mut self, screen: DisplayId, area: Bounds<Pixels>) {
        self.recorded = Some((screen, area));
    }

    pub fn is_recorded(&self) -> bool {
        self.recorded.is_some()
    }

    pub fn ready(&self) -> Option<(&Screen, Bounds<Pixels>)> {
        let drag = self.drag.as_ref().filter(|_| !self.held && self.recorded.is_none())?;
        Some((&drag.screen, region(drag.from, drag.to)))
    }

    fn region(&self) -> Option<Bounds<Pixels>> {
        self.drag.as_ref().map(|drag| region(drag.from, drag.to))
    }

    pub fn on_screen(&self, screen: &Screen, kind: Kind) -> OnScreen {
        let here = on_layout(screen);
        let labelled = match kind {
            Kind::Shot => self.pointer,
            Kind::Video => self.drag.as_ref().map(|drag| drag.screen.id),
        };
        let region = self.region();
        let local = |area: Bounds<Pixels>| bounds(area.origin - screen.origin, area.size);
        OnScreen {
            part: region.and_then(|region| part_on(region, here)),
            label: region
                .filter(|_| self.held && labelled == Some(screen.id))
                .map(|region| (region, clip(region, here))),
            ready: self.ready().filter(|(on, _)| on.id == screen.id).map(|(_, region)| local(region)),
            recorded: self.recorded.filter(|(on, _)| *on == screen.id).map(|(_, area)| local(area)),
            pointer: self.pointer == Some(screen.id),
        }
    }
}

pub fn on_layout(screen: &Screen) -> Bounds<Pixels> {
    bounds(screen.origin, screen.size)
}

fn under(at: Point<Pixels>, screens: &[Screen]) -> Option<&Screen> {
    let places: Vec<Bounds<Pixels>> = screens.iter().map(on_layout).collect();
    screens.get(screen_at(at, &places)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};
    use std::time::Duration;

    fn screens() -> Vec<Screen> {
        let screen = |id, name: &'static str, x: f32, width: f32, height: f32| Screen {
            id: DisplayId::new(id),
            name: name.into(),
            size: size(px(width), px(height)),
            origin: point(px(x), px(0.0)),
            refresh: Duration::from_millis(16),
        };
        vec![screen(1, "DP-1", 0.0, 2560.0, 1440.0), screen(2, "DP-2", 2560.0, 3072.0, 1728.0)]
    }

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        bounds(at(x, y), size(px(width), px(height)))
    }

    fn drag(from: Point<Pixels>, to: Point<Pixels>, kind: Kind) -> Selection {
        let mut selection = Selection::default();
        selection.press(from, CaptureMode::Region, &screens());
        selection.follow(to, kind, &screens());
        selection
    }

    #[test]
    fn a_drag_carries_on_over_the_next_screen_and_back() {
        let screens = screens();
        let mut selection = drag(at(2000.0, 300.0), at(3000.0, 900.0), Kind::Shot);
        let [left, right] = [0, 1].map(|index| selection.on_screen(&screens[index], Kind::Shot));
        assert_eq!(left.part, Some(rect(2000.0, 300.0, 560.0, 600.0)));
        assert_eq!(right.part, Some(rect(0.0, 300.0, 440.0, 600.0)));
        assert_eq!(left.label, None);
        assert_eq!(right.label, Some((rect(2000.0, 300.0, 1000.0, 600.0), rect(0.0, 300.0, 440.0, 600.0))));

        selection.follow(at(1500.0, 200.0), Kind::Shot, &screens);
        let [left, right] = [0, 1].map(|index| selection.on_screen(&screens[index], Kind::Shot));
        assert_eq!(left.part, Some(rect(1500.0, 200.0, 500.0, 100.0)));
        assert!(left.label.is_some());
        assert_eq!(right, OnScreen::default());
    }

    #[test]
    fn letting_go_ends_the_drag_on_any_screen_and_past_the_desktop() {
        for to in [at(2100.0, 400.0), at(3000.0, 900.0), at(9000.0, 5000.0), at(-50.0, -50.0)] {
            let mut selection = drag(at(2000.0, 300.0), to, Kind::Shot);
            let picked = selection.release(CaptureMode::Region, Kind::Shot, &screens());
            assert_eq!(picked, Some(Picked::Region(region(at(2000.0, 300.0), to))));
            selection.follow(at(10.0, 10.0), Kind::Shot, &screens());
            assert_eq!(selection.region(), None, "a move after letting go changes nothing");
            assert_eq!(selection.release(CaptureMode::Region, Kind::Shot, &screens()), None);
        }
    }

    #[test]
    fn a_click_picks_nothing() {
        let mut selection = drag(at(100.0, 100.0), at(102.0, 300.0), Kind::Shot);
        assert_eq!(selection.release(CaptureMode::Region, Kind::Shot, &screens()), None);
        assert_eq!(selection.region(), None);
    }

    #[test]
    fn a_recorded_region_stops_at_the_edge_of_its_screen() {
        let screens = screens();
        let mut selection = drag(at(2000.0, 300.0), at(3000.0, 1600.0), Kind::Video);
        let own = rect(2000.0, 300.0, 560.0, 1140.0);
        assert_eq!(selection.on_screen(&screens[0], Kind::Video).label, Some((own, own)));
        assert_eq!(selection.on_screen(&screens[1], Kind::Video).part, None);
        assert_eq!(selection.ready(), None, "not while the button is down");
        assert_eq!(selection.release(CaptureMode::Region, Kind::Video, &screens), None);
        assert_eq!(selection.ready(), Some((&screens[0], own)));

        selection.record(screens[0].id, own);
        assert_eq!(selection.ready(), None);
        assert_eq!(selection.on_screen(&screens[0], Kind::Video).recorded, Some(own));
        assert_eq!(selection.on_screen(&screens[1], Kind::Video).recorded, None);

        let back = drag(at(3000.0, 300.0), at(2000.0, 200.0), Kind::Video);
        assert_eq!(back.region(), Some(rect(2560.0, 200.0, 440.0, 100.0)));
    }

    #[test]
    fn a_whole_screen_pick_takes_the_screen_the_pointer_is_on() {
        let screens = screens();
        let mut selection = Selection::default();
        selection.press(at(100.0, 100.0), CaptureMode::Screen, &screens);
        selection.follow(at(3000.0, 100.0), Kind::Shot, &screens);
        assert!(selection.on_screen(&screens[1], Kind::Shot).pointer);
        assert_eq!(selection.on_screen(&screens[1], Kind::Shot).part, None);
        let picked = selection.release(CaptureMode::Screen, Kind::Shot, &screens);
        assert_eq!(picked, Some(Picked::Screen(screens[1].clone())));
    }
}
