use crate::draw::keep_focus;
use crate::drawer::Drawer;
use crate::tokens::{DOT, NOTE_SWATCHES, TAB_CLOSE, TAB_CLOSE_ICON, TAB_GAP, TAB_HEIGHT, TAB_PAD_END, TAB_WIDTH_MAX};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, Hsla, InteractiveElement, IntoElement, MouseButton, ParentElement, ScrollEvent,
    SharedString, StatefulInteractiveElement, Styled, div, point, px,
};
use nova_look::tokens::{ICON_GAP, RADIUS_SEGMENT, ROW_INSET};
use nova_look::{Glyph, Icon, Theme, scrolled};
use nova_notes_api::{NoteSummary, Notes};

pub(crate) const UNNAMED: &str = "New note";

pub(crate) fn shown_name(note: &NoteSummary) -> SharedString {
    if note.name.is_empty() { UNNAMED.into() } else { note.name.clone().into() }
}

pub(crate) fn swatch(theme: &Theme, color: u8) -> Hsla {
    let index = NOTE_SWATCHES.get(usize::from(color)).copied().unwrap_or_default();
    theme.swatches[index]
}

pub(crate) fn dot(theme: &Theme, color: u8) -> Div {
    div().size(DOT).flex_none().rounded_full().bg(swatch(theme, color))
}

impl Drawer {
    pub(crate) fn tabs(&self, notes: &Notes, cx: &mut Context<Self>) -> AnyElement {
        let tabs: Vec<AnyElement> = notes
            .open
            .iter()
            .filter_map(|id| notes.notes.iter().find(|note| note.id == *id))
            .map(|note| self.tab(note, cx))
            .collect();
        let handle = self.tab_scroll.clone();
        div()
            .id("notes-tabs")
            .h(TAB_HEIGHT)
            .flex_none()
            .w_full()
            .flex()
            .gap(TAB_GAP)
            .overflow_x_hidden()
            .track_scroll(&self.tab_scroll)
            .on_scroll(cx.listener(move |_, event: &ScrollEvent, _, cx| {
                let (turned, offset) = (scrolled(event), handle.offset());
                let by = if turned.x == px(0.0) { turned.y } else { turned.x };
                handle.set_offset(point((offset.x + by).clamp(-handle.max_offset().x, px(0.0)), offset.y));
                cx.stop_propagation();
                cx.notify();
            }))
            .children(tabs)
            .into_any_element()
    }

    fn tab(&self, note: &NoteSummary, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let (hover, active) = (theme.hover(), self.note_in_view() == Some(note.id.as_str()));
        let (picked, closed, middle) = (note.id.clone(), note.id.clone(), note.id.clone());
        let close = div()
            .id(SharedString::from(format!("tab-close-{}", note.id)))
            .size(TAB_CLOSE)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .hover(move |style| style.bg(hover))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |drawer, _, _, cx| {
                cx.stop_propagation();
                drawer.close(&closed, cx);
            }))
            .child(Icon::new(Glyph::CLOSE).size(TAB_CLOSE_ICON).color(theme.fg_dim()));
        div()
            .id(SharedString::from(format!("tab-{}", note.id)))
            .h(TAB_HEIGHT)
            .max_w(TAB_WIDTH_MAX)
            .flex_none()
            .pl(ROW_INSET)
            .pr(TAB_PAD_END)
            .rounded(RADIUS_SEGMENT)
            .flex()
            .items_center()
            .gap(ICON_GAP)
            .cursor_pointer()
            .text_color(if active { theme.fg } else { theme.fg_dim() })
            .when(active, |tab| tab.bg(theme.selected()))
            .when(!active, |tab| tab.hover(move |style| style.bg(hover)))
            .on_mouse_down(MouseButton::Left, keep_focus)
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |drawer, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    drawer.close(&middle, cx);
                }),
            )
            .on_click(cx.listener(move |drawer, _, _, cx| drawer.pick(&picked, cx)))
            .child(dot(&theme, note.color))
            .child(div().min_w_0().truncate().child(shown_name(note)))
            .child(close)
            .into_any_element()
    }
}
