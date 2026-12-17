use crate::editing::Editing;
use crate::history::{Change, History, Step};
use crate::paragraphs::Paragraphs;
use gpui::{Context, EventEmitter};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentEvent {
    Changed,
    Moved,
    Refused,
}

pub struct Document {
    pub(crate) editing: Editing,
    pub(crate) paragraphs: Paragraphs,
    pub(crate) marked: Option<Range<usize>>,
    history: History,
    max_bytes: usize,
}

impl EventEmitter<DocumentEvent> for Document {}

impl Document {
    pub fn new(text: &str, cursor: usize, max_bytes: usize) -> Self {
        let mut editing = Editing { text: text.to_owned(), multiline: true, ..Editing::default() };
        editing.move_to(cursor, false);
        Self { paragraphs: Paragraphs::of(text), editing, marked: None, history: History::default(), max_bytes }
    }

    pub fn text(&self) -> &str {
        self.editing.text()
    }

    pub fn cursor(&self) -> usize {
        self.editing.cursor
    }

    pub fn follow(&mut self, text: &str, cx: &mut Context<Self>) {
        let mine = self.text();
        if mine == text {
            return;
        }
        let mut step = Step {
            change: Change::Whole,
            at: 0,
            removed: mine.to_owned(),
            inserted: text.to_owned(),
            before: self.editing.selection(),
        };
        let cursor = self.editing.cursor;
        self.history.break_group();
        self.put(&step.removed, &step.inserted, 0);
        self.editing.move_to(cursor, false);
        step.before = cursor..cursor;
        self.history.record(step);
        self.marked = None;
        cx.emit(DocumentEvent::Moved);
        cx.notify();
    }

    pub(crate) fn edit(&mut self, range: Range<usize>, new: &str, change: Change, cx: &mut Context<Self>) -> bool {
        let range = self.editing.boundary(range.start)..self.editing.boundary(range.end.max(range.start));
        if new.len() > range.len() && self.text().len() - range.len() + new.len() > self.max_bytes {
            cx.emit(DocumentEvent::Refused);
            return false;
        }
        let removed = self.text()[range.clone()].to_owned();
        let before = self.editing.selection();
        self.editing.replace(range.clone(), new);
        let inserted = self.text()[range.start..self.editing.cursor].to_owned();
        self.marked = None;
        if removed == inserted {
            cx.notify();
            return true;
        }
        self.history.record(Step { change, at: range.start, removed, inserted, before });
        self.paragraphs = Paragraphs::of(self.editing.text());
        cx.emit(DocumentEvent::Changed);
        cx.notify();
        true
    }

    pub(crate) fn select_by(&mut self, cx: &mut Context<Self>, select: impl FnOnce(&mut Editing)) {
        let before = self.editing.selection();
        let cursor = self.editing.cursor;
        select(&mut self.editing);
        if self.editing.selection() != before || self.editing.cursor != cursor {
            self.history.break_group();
            self.marked = None;
            cx.emit(DocumentEvent::Moved);
            cx.notify();
        }
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.history.undo() else { return };
        self.put(&step.inserted, &step.removed, step.at);
        self.editing.select(step.before);
        self.turned(cx);
    }

    pub(crate) fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(step) = self.history.redo() else { return };
        self.put(&step.removed, &step.inserted, step.at);
        self.editing.move_to(step.end(), false);
        self.turned(cx);
    }

    pub(crate) fn replaced(&self, range: Option<Range<usize>>) -> Range<usize> {
        range
            .map(|range| self.editing.range_from_utf16(&range))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.editing.selection())
    }

    fn put(&mut self, old: &str, new: &str, at: usize) {
        self.editing.text.replace_range(at..at + old.len(), new);
        self.paragraphs = Paragraphs::of(self.editing.text());
    }

    fn turned(&mut self, cx: &mut Context<Self>) {
        self.marked = None;
        cx.emit(DocumentEvent::Changed);
        cx.notify();
    }
}
