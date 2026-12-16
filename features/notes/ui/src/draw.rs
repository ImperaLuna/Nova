use crate::NAME;
use crate::drawer::Drawer;
use crate::tokens::{BANNER_HEIGHT, BANNER_TINT, HEAD_HEIGHT, SEARCH_HEIGHT};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div,
};
use nova_look::tokens::{
    BAR_GAP, FONT_DISPLAY, FONT_SIZE_DISPLAY, GAP, ICON_GAP, PAD, PILL_BUTTON_SIZE, QUICK_SETTINGS_GAP,
    QUICK_SETTINGS_PAD, RADIUS_CONTROL, RADIUS_ROW, WEIGHT_TITLE,
};
use nova_look::{Glyph, Icon, LookStyled, RoundButton, Theme, bytes};
use nova_notes_api::NOTE_MAX_BYTES;
use nova_stage::Stage;

pub(crate) fn keep_focus(_: &MouseDownEvent, window: &mut Window, _: &mut gpui::App) {
    window.prevent_default();
}

impl Render for Drawer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.open {
            self.place_focus(window, cx);
        }
        let notes = self.notes(cx).cloned();
        let banners = self.banners(notes.as_ref(), cx);
        let body = match (&notes, self.note_in_view()) {
            (Some(notes), Some(id)) => self.paper(notes, id, cx),
            (Some(notes), None) => self.list(notes, banners.len(), cx),
            (None, _) => div().flex_1().into_any_element(),
        };
        let tabs = notes.as_ref().filter(|notes| !notes.open.is_empty()).map(|notes| self.tabs(notes, cx));
        let column = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(QUICK_SETTINGS_GAP)
            .child(self.head(cx))
            .child(self.search_field(cx))
            .children(tabs)
            .child(body)
            .children(banners);
        div()
            .id("notes-drawer")
            .size_full()
            .relative()
            .body_text(cx)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .absolute()
                    .left(QUICK_SETTINGS_PAD)
                    .right(QUICK_SETTINGS_PAD)
                    .top(BAR_GAP)
                    .bottom(QUICK_SETTINGS_PAD)
                    .child(column),
            )
    }
}

impl Drawer {
    fn head(&self, cx: &mut Context<Self>) -> AnyElement {
        let primary = Theme::of(cx).primary;
        let screen = self.screen.id;
        let title = div()
            .flex_1()
            .flex()
            .gap(ICON_GAP)
            .font_family(FONT_DISPLAY)
            .text_size(FONT_SIZE_DISPLAY)
            .child("Your")
            .child(div().italic().text_color(primary).child("notes"));
        let create = cx.listener(|drawer, _, _, cx| drawer.create(cx));
        div()
            .h(HEAD_HEIGHT)
            .flex_none()
            .flex()
            .items_center()
            .gap(GAP)
            .child(title)
            .child(
                RoundButton::new("notes-new", Glyph::PLUS, PILL_BUTTON_SIZE)
                    .on(true)
                    .build(cx, create)
                    .on_mouse_down(MouseButton::Left, keep_focus),
            )
            .child(
                RoundButton::new("notes-hide", Glyph::RIGHT, PILL_BUTTON_SIZE)
                    .build(cx, move |_, _, cx| Stage::close(NAME, screen, cx))
                    .on_mouse_down(MouseButton::Left, keep_focus),
            )
            .into_any_element()
    }

    fn search_field(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx);
        let (fill, dim) = (theme.hover(), theme.fg_dim());
        div()
            .h(SEARCH_HEIGHT)
            .flex_none()
            .px(PAD)
            .rounded(RADIUS_CONTROL)
            .bg(fill)
            .flex()
            .items_center()
            .gap(GAP)
            .on_key_down(cx.listener(Self::search_key))
            .child(Icon::new(Glyph::SEARCH).color(dim))
            .child(div().flex_1().min_w_0().child(self.search.clone()))
            .into_any_element()
    }

    fn banners(&self, notes: Option<&nova_notes_api::Notes>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = Theme::of(cx).clone();
        let banner = || {
            div()
                .h(BANNER_HEIGHT)
                .flex_none()
                .px(PAD)
                .rounded(RADIUS_ROW)
                .flex()
                .items_center()
                .gap(GAP)
                .bg(theme.surface_raised())
        };
        let warned = |words: String| {
            banner()
                .bg(theme.tint(theme.error, BANNER_TINT))
                .child(div().flex_1().min_w_0().truncate().child(words))
                .into_any_element()
        };
        let mut banners = Vec::new();
        banners.extend(notes.and_then(|notes| notes.problem.clone()).map(warned));
        if self.notebook.read(cx).refused {
            banners.push(warned(format!("A note holds up to {}", bytes::bytes(NOTE_MAX_BYTES as u64))));
        }
        if let Some(deleted) = notes.and_then(|notes| notes.deleted.as_ref()) {
            let name = if deleted.name.is_empty() { crate::tabs::UNNAMED } else { deleted.name.as_str() };
            let undo = div()
                .id("notes-undo")
                .flex_none()
                .cursor_pointer()
                .text_color(theme.primary)
                .font_weight(WEIGHT_TITLE)
                .on_mouse_down(MouseButton::Left, keep_focus)
                .on_click(cx.listener(|drawer, _, _, cx| drawer.undo_delete(cx)))
                .child("Undo");
            let words = div().flex_1().min_w_0().truncate().child(format!("Deleted \"{name}\""));
            banners.push(banner().child(words).child(undo).into_any_element());
        }
        banners
    }
}
