use std::collections::VecDeque;
use std::ops::Range;

const STEPS_MAX: usize = 1000;
const BYTES_MAX: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Typed,
    Deleted,
    Composed,
    Whole,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub change: Change,
    pub at: usize,
    pub removed: String,
    pub inserted: String,
    pub before: Range<usize>,
}

impl Step {
    fn bytes(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }

    pub fn end(&self) -> usize {
        self.at + self.inserted.len()
    }

    fn absorb(&mut self, next: &Step) -> bool {
        match (self.change, next.change) {
            (Change::Typed, Change::Typed) => {
                let starts_a_word =
                    self.inserted.ends_with(char::is_whitespace) && !next.inserted.starts_with(char::is_whitespace);
                if !next.removed.is_empty() || next.at != self.end() || starts_a_word || next.inserted.contains('\n') {
                    return false;
                }
                self.inserted.push_str(&next.inserted);
            }
            (Change::Deleted, Change::Deleted) if next.at + next.removed.len() == self.at => {
                self.removed.insert_str(0, &next.removed);
                self.at = next.at;
            }
            (Change::Deleted, Change::Deleted) if next.at == self.at => self.removed.push_str(&next.removed),
            (Change::Composed, Change::Composed | Change::Typed) => {
                let replaced = next.at..next.at + next.removed.len();
                if replaced.start < self.at || replaced.end > self.end() {
                    return false;
                }
                self.inserted.replace_range(replaced.start - self.at..replaced.end - self.at, &next.inserted);
                self.change = next.change;
            }
            _ => return false,
        }
        true
    }
}

#[derive(Debug, Default)]
pub(crate) struct History {
    done: VecDeque<Step>,
    undone: Vec<Step>,
    bytes: usize,
    broken: bool,
}

impl History {
    pub fn record(&mut self, step: Step) {
        self.undone.clear();
        let joins = !std::mem::take(&mut self.broken);
        match self.done.back_mut() {
            Some(last) if joins => {
                let before = last.bytes();
                if last.absorb(&step) {
                    self.bytes = self.bytes + last.bytes() - before;
                } else {
                    self.push(step);
                }
            }
            _ => self.push(step),
        }
        while self.done.len() > STEPS_MAX || (self.bytes > BYTES_MAX && self.done.len() > 1) {
            let Some(oldest) = self.done.pop_front() else { break };
            self.bytes -= oldest.bytes();
        }
    }

    pub fn break_group(&mut self) {
        self.broken = true;
    }

    pub fn undo(&mut self) -> Option<Step> {
        let step = self.done.pop_back()?;
        self.bytes -= step.bytes();
        self.undone.push(step.clone());
        self.broken = true;
        Some(step)
    }

    pub fn redo(&mut self) -> Option<Step> {
        let step = self.undone.pop()?;
        self.push(step.clone());
        self.broken = true;
        Some(step)
    }

    fn push(&mut self, step: Step) {
        self.bytes += step.bytes();
        self.done.push_back(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(change: Change, at: usize, removed: &str, inserted: &str) -> Step {
        Step { change, at, removed: removed.into(), inserted: inserted.into(), before: at..at }
    }

    fn undone(history: &mut History) -> Option<(usize, String, String)> {
        history.undo().map(|step| (step.at, step.removed, step.inserted))
    }

    #[test]
    fn typing_undoes_a_word_at_a_time() {
        let mut history = History::default();
        for (at, character) in "one two".char_indices() {
            history.record(step(Change::Typed, at, "", &character.to_string()));
        }
        assert_eq!(undone(&mut history), Some((4, String::new(), "two".into())));
        assert_eq!(undone(&mut history), Some((0, String::new(), "one ".into())));
        assert_eq!(undone(&mut history), None);
    }

    #[test]
    fn backspace_and_delete_each_undo_as_one() {
        let mut history = History::default();
        history.record(step(Change::Deleted, 2, "c", ""));
        history.record(step(Change::Deleted, 1, "b", ""));
        history.record(step(Change::Deleted, 1, "d", ""));
        assert_eq!(undone(&mut history), Some((1, "bcd".into(), String::new())));
    }

    #[test]
    fn a_paste_is_a_step_of_its_own() {
        let mut history = History::default();
        history.record(step(Change::Typed, 0, "", "a"));
        history.record(step(Change::Whole, 1, "", "pasted"));
        history.record(step(Change::Typed, 7, "", "b"));
        assert_eq!(undone(&mut history).map(|step| step.2), Some("b".into()));
        assert_eq!(undone(&mut history).map(|step| step.2), Some("pasted".into()));
    }

    #[test]
    fn moving_the_caret_starts_a_new_step() {
        let mut history = History::default();
        history.record(step(Change::Typed, 0, "", "a"));
        history.break_group();
        history.record(step(Change::Typed, 1, "", "b"));
        assert_eq!(undone(&mut history).map(|step| step.2), Some("b".into()));
    }

    #[test]
    fn composing_undoes_as_the_word_it_ended_as() {
        let mut history = History::default();
        history.record(step(Change::Composed, 3, "", "n"));
        history.record(step(Change::Composed, 3, "n", "ni"));
        history.record(step(Change::Typed, 3, "ni", "你"));
        assert_eq!(undone(&mut history), Some((3, String::new(), "你".into())));
    }

    #[test]
    fn redo_goes_forward_until_something_new_is_typed() {
        let mut history = History::default();
        history.record(step(Change::Whole, 0, "", "x"));
        history.undo();
        assert!(history.redo().is_some());
        history.undo();
        history.record(step(Change::Typed, 0, "", "y"));
        assert!(history.redo().is_none());
    }
}
