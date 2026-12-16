use crate::draw::keep_focus;
use crate::drawer::Drawer;
use crate::tabs::swatch;
use crate::tokens::{DOT, DOT_PICKED, FOOT_HEIGHT, SAVE_HEIGHT, SWATCH_WIDTH, TEXT_PAD, TITLE_HEIGHT};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, StatefulInteractiveElement,
    Styled, div,
};
use nova_look::tokens::{
    CHIP_PAD, DIVIDER_WIDTH, FONT_SIZE_HEADING, FONT_SIZE_SMALL, GAP, ICON_GAP, PILL_BUTTON_GAP, PILL_BUTTON_SIZE,
    RADIUS_CARD, WEIGHT_TITLE,
};
use nova_look::{Glyph, RoundButton, Theme};
use nova_notes_api::{Command, NOTE_COLORS, NoteSummary, Notes};

impl Drawer {
    pub(crate) fn paper(&self, notes: &Notes, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let raised = Theme::of(cx).surface_raised();
        let paper = div().flex_1().min_h_0().w_full().rounded(RADIUS_CARD).bg(raised).flex().flex_col();
        let Some(note) = notes.notes.iter().find(|note| note.id == id).filter(|_| self.is_bound(id)) else {
            return paper.into_any_element();
        };
        let text = div().flex_1().min_h_0().w_full().p(TEXT_PAD).child(self.area.clone());
        paper.child(self.title_row(note, cx)).child(text).child(self.foot(notes, note, cx)).into_any_element()
    }

    fn title_row(&self, note: &NoteSummary, cx: &mut Context<Self>) -> AnyElement {
        let line = Theme::of(cx).outline();
        let (pinned, id, deleted) = (note.pinned, note.id.clone(), note.id.clone());
        let pin = cx.listener(move |drawer, _, _, cx| {
            drawer.change(Command::PinNote { id: id.clone(), pinned: !pinned }, cx);
        });
        let delete = cx.listener(move |drawer, _, _, cx| drawer.delete(&deleted, cx));
        let mut pin_button = RoundButton::new("note-pin", Glyph::PIN, PILL_BUTTON_SIZE).quiet().lit(pinned);
        if pinned {
            pin_button = pin_button.filled();
        }
        let title = div()
            .flex_1()
            .min_w_0()
            .text_size(FONT_SIZE_HEADING)
            .font_weight(WEIGHT_TITLE)
            .on_key_down(cx.listener(Self::title_key))
            .child(self.title.clone());
        div()
            .h(TITLE_HEIGHT)
            .flex_none()
            .w_full()
            .pl(TEXT_PAD)
            .pr(GAP)
            .border_b(DIVIDER_WIDTH)
            .border_color(line)
            .flex()
            .items_center()
            .gap(PILL_BUTTON_GAP)
            .child(title)
            .child(pin_button.build(cx, pin).on_mouse_down(MouseButton::Left, keep_focus))
            .child(
                RoundButton::new("note-delete", Glyph::TRASH, PILL_BUTTON_SIZE)
                    .quiet()
                    .build(cx, delete)
                    .on_mouse_down(MouseButton::Left, keep_focus),
            )
            .into_any_element()
    }

    fn foot(&self, notes: &Notes, note: &NoteSummary, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::of(cx).clone();
        let notebook = self.notebook.read(cx);
        let saved = note.saved && !notebook.has_unsent(&note.id);
        let state = match (notebook.is_connected() && notes.problem.is_none(), saved) {
            (false, _) => "",
            (true, true) => "Saved",
            (true, false) => "Soft saved",
        };
        let swatches: Vec<AnyElement> = (0..NOTE_COLORS).map(|color| self.color_button(note, color, cx)).collect();
        let save = div()
            .id("note-save")
            .h(SAVE_HEIGHT)
            .flex_none()
            .px(CHIP_PAD)
            .rounded_full()
            .bg(theme.surface_raised())
            .text_color(theme.fg)
            .flex()
            .items_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, keep_focus)
            .on_click(cx.listener(|drawer, _, _, cx| drawer.save(cx)))
            .child("Save");
        div()
            .h(FOOT_HEIGHT)
            .flex_none()
            .w_full()
            .pl(TEXT_PAD)
            .pr(GAP)
            .border_t(DIVIDER_WIDTH)
            .border_color(theme.outline())
            .flex()
            .items_center()
            .gap(ICON_GAP)
            .text_size(FONT_SIZE_SMALL)
            .text_color(theme.fg_dim())
            .child(div().flex_1().min_w_0().truncate().child(state))
            .children(swatches)
            .when(!saved, |foot| foot.child(save))
            .into_any_element()
    }

    fn color_button(&self, note: &NoteSummary, color: u8, cx: &mut Context<Self>) -> AnyElement {
        let fill = swatch(Theme::of(cx), color);
        let size = if note.color == color { DOT_PICKED } else { DOT };
        let id = note.id.clone();
        div()
            .id(("note-color", usize::from(color)))
            .w(SWATCH_WIDTH)
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, keep_focus)
            .on_click(cx.listener(move |drawer, _, _, cx| {
                drawer.change(Command::ColorNote { id: id.clone(), color }, cx);
            }))
            .child(div().size(size).rounded_full().bg(fill))
            .into_any_element()
    }
}
