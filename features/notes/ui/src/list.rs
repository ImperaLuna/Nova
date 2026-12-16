use crate::draw::keep_focus;
use crate::drawer::Drawer;
use crate::rows::{Layout, Row, card_height, list_room, rows};
use crate::tabs::{dot, shown_name};
use crate::tokens::{
    BLANK_ICON, CARD_LINE_GAP, CARD_NAME_HEIGHT, CARD_STATE_HEIGHT, GROUP_HEIGHT, GROUP_PAD, SNIPPET_LINE,
};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, ScrollEvent, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use nova_look::tokens::{
    FONT_DISPLAY, FONT_SIZE_DISPLAY, FONT_SIZE_MICRO, FONT_SIZE_SMALL, GAP, ICON_GAP, PAD, RADIUS_CARD, WEIGHT_TITLE,
};
use nova_look::{Glyph, Icon, Theme, scrolled};
use nova_notes_api::{NoteSummary, Notes};

const SOFT_SAVED: &str = "Soft saved";

impl Drawer {
    pub(crate) fn list(&self, notes: &Notes, banners: usize, cx: &mut Context<Self>) -> AnyElement {
        let searched = !self.query.is_empty();
        if searched && self.found.is_none() {
            return div().flex_1().into_any_element();
        }
        let shown = rows(&notes.notes, self.found.as_deref().filter(|_| searched));
        if shown.is_empty() {
            return blank(searched, cx);
        }
        let room = list_room(f32::from(self.screen.size.height), !notes.open.is_empty(), banners);
        let layout = Layout::of(shown);
        let furthest = layout.furthest(room);
        let scroll = self.scroll.min(furthest);
        let now = jiff::Zoned::now();
        let theme = Theme::of(cx).clone();
        let mut drawn = Vec::new();
        for index in layout.visible(scroll, room) {
            let (top, row) = layout.placed[index];
            let content = match row {
                Row::Group(name) => div()
                    .h(GROUP_HEIGHT)
                    .px(GROUP_PAD)
                    .flex()
                    .items_end()
                    .text_size(FONT_SIZE_MICRO)
                    .font_weight(WEIGHT_TITLE)
                    .text_color(theme.fg_dim())
                    .child(name)
                    .into_any_element(),
                Row::Note(note) => self.card(note, crate::when::when(note.changed, &now), cx),
            };
            drawn.push(div().absolute().left_0().right_0().top(px(top - scroll)).child(content));
        }
        div()
            .id("notes-list")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(move |drawer, event: &ScrollEvent, _, cx| {
                drawer.scroll = (scroll - f32::from(scrolled(event).y)).clamp(0.0, furthest);
                cx.stop_propagation();
                cx.notify();
            }))
            .children(drawn)
            .into_any_element()
    }

    fn card(&self, note: &NoteSummary, when: String, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let (dim, hover, id) = (theme.fg_dim(), theme.selected(), note.id.clone());
        let name = div()
            .h(CARD_NAME_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap(ICON_GAP)
            .child(dot(&theme, note.color))
            .child(div().flex_1().min_w_0().truncate().font_weight(WEIGHT_TITLE).child(shown_name(note)))
            .child(div().flex_none().text_size(FONT_SIZE_SMALL).text_color(dim).child(when));
        let lines = note.excerpt.iter().map(|line| {
            div().h(SNIPPET_LINE).flex().items_center().child(div().min_w_0().truncate().child(line.clone()))
        });
        let snippet = div().flex_none().flex().flex_col().text_size(FONT_SIZE_SMALL).text_color(dim).children(lines);
        let state = note.file.clone().filter(|_| note.saved).map_or_else(|| SOFT_SAVED.into(), SharedString::from);
        div()
            .id(SharedString::from(format!("note-{}", note.id)))
            .h(px(card_height(note.excerpt.len())))
            .w_full()
            .p(PAD)
            .rounded(RADIUS_CARD)
            .bg(theme.surface_raised())
            .hover(move |style| style.bg(hover))
            .cursor_pointer()
            .flex()
            .flex_col()
            .gap(CARD_LINE_GAP)
            .on_mouse_down(MouseButton::Left, keep_focus)
            .on_click(cx.listener(move |drawer, _, _, cx| drawer.pick(&id, cx)))
            .child(name)
            .when(!note.excerpt.is_empty(), |card| card.child(snippet))
            .child(
                div()
                    .h(CARD_STATE_HEIGHT)
                    .flex_none()
                    .truncate()
                    .text_size(FONT_SIZE_MICRO)
                    .text_color(dim)
                    .child(state),
            )
            .into_any_element()
    }
}

fn blank(searched: bool, cx: &gpui::App) -> AnyElement {
    let (glyph, heading, hint) = match searched {
        true => (Glyph::SEARCH, "No matches", "Try another word."),
        false => (Glyph::DOCUMENT, "No notes yet", "Press + to write one."),
    };
    let dim = Theme::of(cx).fg_dim();
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(GAP)
        .child(Icon::new(glyph).size(BLANK_ICON).color(dim))
        .child(div().font_family(FONT_DISPLAY).text_size(FONT_SIZE_DISPLAY).child(heading))
        .child(div().text_color(dim).child(hint))
        .into_any_element()
}
