use crate::area_draw::{self, Frame};
use crate::area_keys::{Key, Rows};
use crate::area_layout::{Lines, Metrics, Top};
use crate::document::Document;
use crate::editing::Editing;
use crate::history::Change;
use crate::{plain_text, scrolled};
use gpui::{
    App, Bounds, ClipboardItem, Context, Entity, EntityInputHandler, FocusHandle, KeyDownEvent, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollEvent, SharedString, Subscription, UTF16Selection, Window, point, px, size,
};
use std::ops::Range;

pub struct TextArea {
    pub(crate) focus: FocusHandle,
    pub(crate) selecting: bool,
    document: Option<(Entity<Document>, Subscription)>,
    placeholder: SharedString,
    metrics: Option<Metrics>,
    bounds: Bounds<Pixels>,
    caret: Option<Bounds<Pixels>>,
    top: Top,
    goal: Option<Pixels>,
    reveal: bool,
    seen: (usize, usize),
}

impl TextArea {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            selecting: false,
            document: None,
            placeholder: SharedString::default(),
            metrics: None,
            bounds: Bounds::default(),
            caret: None,
            top: Top::default(),
            goal: None,
            reveal: false,
            seen: (0, 0),
        }
    }

    pub fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn set_document(&mut self, document: Option<Entity<Document>>, cx: &mut Context<Self>) {
        if self.document.as_ref().map(|(mine, _)| mine) == document.as_ref() {
            return;
        }
        self.document = document.map(|document| {
            let changed = cx.observe(&document, |_, _, cx| cx.notify());
            (document, changed)
        });
        self.top = Top::default();
        self.goal = None;
        self.reveal = true;
        self.selecting = false;
        cx.notify();
    }

    fn document(&self) -> Option<Entity<Document>> {
        self.document.as_ref().map(|(document, _)| document.clone())
    }

    fn with_lines<T>(&self, window: &Window, cx: &App, work: impl FnOnce(&Lines<'_>) -> T) -> Option<T> {
        let (document, metrics) = (self.document()?, self.metrics.as_ref()?);
        Some(work(&Lines { document: document.read(cx), metrics, window }))
    }

    pub(crate) fn lay_out(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Frame> {
        let document = self.document()?;
        let metrics = area_draw::metrics(bounds, window);
        let resized = self.metrics.as_ref().is_some_and(|before| before.height != metrics.height);
        let document = document.read(cx);
        let seen = (document.cursor(), document.text().len());
        let moved = seen != self.seen;
        let lines = Lines { document, metrics: &metrics, window };
        let mut top = self.top;
        if self.reveal || moved || resized {
            top = lines.reveal(top, document.cursor());
        }
        top = lines.settle(top);
        let frame = area_draw::frame(&lines, top, bounds, &self.placeholder, cx);
        self.top = top;
        self.caret = frame.caret;
        self.bounds = bounds;
        self.seen = seen;
        self.reveal = false;
        self.metrics = Some(metrics);
        Some(frame)
    }

    pub(crate) fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.alt || stroke.modifiers.platform {
            return;
        }
        let Some(key) = Key::of(&stroke.key, stroke.modifiers.shift, stroke.modifiers.control) else { return };
        let Some(document) = self.document() else { return };
        cx.stop_propagation();
        self.reveal = true;
        cx.notify();
        if !matches!(key, Key::Vertical { .. }) {
            self.goal = None;
        }
        match key {
            Key::Vertical { rows, selecting } => self.vertical(rows, selecting, window, cx),
            Key::RowEnd { end, selecting } => self.row_end(end, selecting, window, cx),
            other => document.update(cx, |document, cx| press(document, other, cx)),
        }
    }

    fn vertical(&mut self, rows: Rows, selecting: bool, window: &Window, cx: &mut Context<Self>) {
        let (Some(document), Some(metrics)) = (self.document(), self.metrics.as_ref()) else { return };
        let page = ((metrics.height / metrics.line_height).floor() as isize - 1).max(1);
        let by = match rows {
            Rows::Up => -1,
            Rows::Down => 1,
            Rows::PageUp => -page,
            Rows::PageDown => page,
        };
        let cursor = document.read(cx).cursor();
        let goal = self.goal;
        let found = self.with_lines(window, cx, |lines| {
            let x = goal.or_else(|| lines.holding(cursor).map(|(_, shaped)| shaped.caret(cursor).x))?;
            Some((lines.vertical(cursor, by, x), x))
        });
        let Some(Some((to, x))) = found else { return };
        self.goal = Some(x);
        document.update(cx, |document, cx| document.select_by(cx, |editing| editing.move_to(to, selecting)));
    }

    fn row_end(&mut self, end: bool, selecting: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else { return };
        let cursor = document.read(cx).cursor();
        let found = self.with_lines(window, cx, |lines| {
            let (_, shaped) = lines.holding(cursor)?;
            let row = shaped.row_at(shaped.caret(cursor).y + lines.metrics.line_height / 2.0);
            Some(if end { shaped.row_end(row) } else { shaped.row_start(row) })
        });
        let Some(Some(to)) = found else { return };
        document.update(cx, |document, cx| document.select_by(cx, |editing| editing.move_to(to, selecting)));
    }

    fn index_at(&self, position: Point<Pixels>, window: &Window, cx: &App) -> Option<usize> {
        let at = point(position.x - self.bounds.left(), position.y - self.bounds.top());
        self.with_lines(window, cx, |lines| lines.index_at(self.top, at))
    }

    pub(crate) fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let (Some(document), Some(at)) = (self.document(), self.index_at(event.position, window, cx)) else { return };
        self.goal = None;
        self.reveal = true;
        self.selecting = event.click_count == 1;
        let shift = event.modifiers.shift;
        document.update(cx, |document, cx| {
            let paragraph = document.paragraphs.range(document.paragraphs.holding(at));
            document.select_by(cx, |editing: &mut Editing| match event.click_count {
                1 => editing.move_to(at, shift),
                2 => editing.select(editing.word_around(at)),
                _ => editing.select(paragraph),
            });
        });
        cx.notify();
    }

    pub(crate) fn drag(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !event.dragging() {
            self.selecting = false;
            return;
        }
        let (Some(document), Some(at)) = (self.document(), self.index_at(event.position, window, cx)) else { return };
        self.reveal = true;
        document.update(cx, |document, cx| document.select_by(cx, |editing| editing.move_to(at, true)));
    }

    pub(crate) fn wheeled(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.top.offset -= scrolled(event).y;
        self.reveal = false;
        cx.stop_propagation();
        cx.notify();
    }
}

fn press(document: &mut Document, key: Key, cx: &mut Context<Document>) {
    let selected = document.editing.selection();
    match key {
        Key::Copy | Key::Cut if !selected.is_empty() => {
            cx.write_to_clipboard(ClipboardItem::new_string(document.text()[selected.clone()].to_owned()));
            if key == Key::Cut {
                document.edit(selected, "", Change::Whole, cx);
            }
        }
        Key::Paste => {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                document.edit(selected, &plain_text(&text), Change::Whole, cx);
            }
        }
        Key::Undo => document.undo(cx),
        Key::Redo => document.redo(cx),
        Key::All => document.select_by(cx, |editing| editing.select(0..editing.text().len())),
        Key::Enter => {
            document.edit(selected, "\n", Change::Typed, cx);
        }
        Key::Tab => {
            document.edit(selected, "\t", Change::Typed, cx);
        }
        Key::Backspace { word } | Key::Delete { word } => {
            let editing = &document.editing;
            let range = match (selected.is_empty(), key) {
                (false, _) => selected,
                (true, Key::Backspace { .. }) => editing.before(word)..editing.cursor,
                (true, _) => editing.cursor..editing.after(word),
            };
            if !range.is_empty() {
                document.edit(range, "", Change::Deleted, cx);
            }
        }
        Key::Sideways { right, selecting, word } => document.select_by(cx, |editing| {
            editing.press(if right { "right" } else { "left" }, selecting, word);
        }),
        Key::TextEnd { end, selecting } => document.select_by(cx, |editing| {
            let to = if end { editing.text().len() } else { 0 };
            editing.move_to(to, selecting);
        }),
        Key::Copy | Key::Cut | Key::Vertical { .. } | Key::RowEnd { .. } => {}
    }
}

impl EntityInputHandler for TextArea {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let document = self.document()?;
        let editing = &document.read(cx).editing;
        let range = editing.range_from_utf16(&range);
        adjusted.replace(editing.utf16_at(range.start)..editing.utf16_at(range.end));
        Some(editing.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let document = self.document()?;
        let editing = &document.read(cx).editing;
        let selected = editing.selection();
        Some(UTF16Selection {
            range: editing.utf16_at(selected.start)..editing.utf16_at(selected.end),
            reversed: editing.cursor < editing.anchor,
        })
    }

    fn marked_text_range(&self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Range<usize>> {
        let document = self.document()?;
        let document = document.read(cx);
        let marked = document.marked.as_ref()?;
        Some(document.editing.utf16_at(marked.start)..document.editing.utf16_at(marked.end))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(document) = self.document() else { return };
        document.update(cx, |document, cx| {
            document.marked = None;
            cx.notify();
        });
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document() else { return };
        self.goal = None;
        self.reveal = true;
        document.update(cx, |document, cx| {
            let range = document.replaced(range);
            document.edit(range, text, Change::Typed, cx);
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        new_selected: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.document() else { return };
        self.reveal = true;
        document.update(cx, |document, cx| {
            let range = document.replaced(range);
            let start = document.editing.boundary(range.start);
            if !document.edit(range, new_text, Change::Composed, cx) {
                return;
            }
            let end = document.editing.cursor;
            if let Some(selected) = new_selected {
                let composing = Editing { text: document.text()[start..end].to_owned(), ..Editing::default() };
                let selected = composing.range_from_utf16(&selected);
                document.editing.select(start + selected.start..start + selected.end);
            }
            document.marked = (end > start).then_some(start..end);
        });
    }

    fn bounds_for_range(
        &mut self,
        _range: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        self.caret.map(|caret| Bounds::new(caret.origin, size(caret.size.width.max(px(1.0)), caret.size.height)))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self.index_at(position, window, cx)?;
        Some(self.document()?.read(cx).editing.utf16_at(at))
    }
}
