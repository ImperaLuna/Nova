use crate::tokens::FALLBACK_REFRESH;
use gpui::{
    App, AppContext, Context, DisplayId, Entity, Pixels, PlatformDisplay, Point, SharedString, Size, Subscription,
};
use std::rc::Rc;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub id: DisplayId,
    pub name: SharedString,
    pub size: Size<Pixels>,
    pub origin: Point<Pixels>,
    pub refresh: Duration,
}

impl Screen {
    fn of(display: &Rc<dyn PlatformDisplay>) -> Self {
        Self {
            id: display.id(),
            name: display.name().unwrap_or_default().into(),
            size: display.bounds().size,
            origin: display.bounds().origin,
            refresh: display.refresh_interval().unwrap_or(FALLBACK_REFRESH),
        }
    }
}

pub struct Screens {
    list: Vec<Screen>,
    _changes: Option<Subscription>,
}

impl Screens {
    pub(crate) fn follow(cx: &mut App) -> Entity<Self> {
        cx.new(|cx: &mut Context<Self>| {
            let screens = cx.weak_entity();
            let changes = cx.observe_displays(move |_, cx| {
                let _ = screens.update(cx, Self::look_again);
            });
            Self { list: Self::look(cx), _changes: Some(changes) }
        })
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        let now = Self::look(cx);
        if now != self.list {
            self.list = now;
            cx.notify();
        }
    }

    fn look(cx: &App) -> Vec<Screen> {
        let mut screens: Vec<Screen> = cx.displays().iter().map(Screen::of).collect();
        screens.sort_by(|a, b| a.name.cmp(&b.name));
        screens
    }

    pub fn list(&self) -> &[Screen] {
        &self.list
    }

    pub fn get(&self, id: DisplayId) -> Option<&Screen> {
        self.list.iter().find(|screen| screen.id == id)
    }

    pub fn for_output(&self, output: Option<&str>) -> Option<&Screen> {
        let named = output.and_then(|name| self.list.iter().find(|screen| screen.name.as_ref() == name));
        named.or(self.list.first())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, size};

    fn screen(id: u64, name: &'static str) -> Screen {
        Screen {
            id: DisplayId::new(id),
            name: name.into(),
            size: size(px(1920.0), px(1080.0)),
            origin: gpui::point(px(0.0), px(0.0)),
            refresh: FALLBACK_REFRESH,
        }
    }

    #[test]
    fn nova_toggle_goes_to_the_focused_output_or_the_first_screen() {
        let screens = Screens { list: vec![screen(1, "DP-1"), screen(2, "DP-2")], _changes: None };
        assert_eq!(screens.for_output(Some("DP-2")).map(|screen| screen.id), Some(DisplayId::new(2)));
        assert_eq!(screens.for_output(None).map(|screen| screen.id), Some(DisplayId::new(1)));
        assert_eq!(screens.for_output(Some("HDMI-A-1")).map(|screen| screen.id), Some(DisplayId::new(1)));
        assert_eq!(Screens { list: Vec::new(), _changes: None }.for_output(None), None);
    }
}
