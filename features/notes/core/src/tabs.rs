use crate::note::{Kept, Note};
use crate::{LOG_SOURCE, Notes, State, no_note, now, trash};
use nova_notes_api::{NOTE_COLORS, NOTES_MAX};
use std::path::Path;

pub(crate) struct Deleted {
    pub id: String,
    tab: Option<usize>,
    was_current: bool,
}

impl Notes {
    pub fn create(&self) -> Result<String, String> {
        let mut state = self.running()?;
        let blank = state.session.current.clone().filter(|id| state.notes.get(id).is_some_and(|k| k.note.is_blank()));
        if let Some(id) = blank {
            return Ok(id);
        }
        if state.notes.len() >= NOTES_MAX {
            return Err(format!("there can be at most {NOTES_MAX} notes"));
        }
        let mut stamp = jiff::Timestamp::now().as_nanosecond() as u64;
        while state.notes.contains_key(&format!("{stamp:016x}")) {
            stamp += 1;
        }
        let id = format!("{stamp:016x}");
        let note = Note {
            id: id.clone(),
            title: String::new(),
            text: String::new(),
            pinned: false,
            color: (state.notes.len() % usize::from(NOTE_COLORS)) as u8,
            revision: 0,
            changed: now(),
            file: None,
        };
        let kept = self.commit(&mut state, note);
        if kept.is_ok() {
            state.session.show(&id);
            state.session.write(&self.sources.session, &self.logger);
        }
        self.publish(&mut state);
        kept.map(|()| id)
    }

    pub fn open(&self, id: &str) -> Result<(), String> {
        let mut state = self.running()?;
        let hidden = state.deleted.as_ref().is_some_and(|deleted| deleted.id == id);
        if hidden || !state.notes.contains_key(id) {
            return Err(no_note(id));
        }
        state.session.show(id);
        state.session.write(&self.sources.session, &self.logger);
        self.publish(&mut state);
        Ok(())
    }

    pub fn close(&self, id: &str) -> Result<(), String> {
        let mut state = self.running()?;
        let blank = state.notes.get(id).ok_or_else(|| no_note(id))?.note.is_blank();
        state.session.close(id);
        if blank {
            match self.store.remove(id) {
                Ok(()) => {
                    state.notes.remove(id);
                    state.session.forget(id);
                }
                Err(e) => self.logger.warn(LOG_SOURCE, &format!("can't drop the empty note {id}: {e}")),
            }
        }
        state.session.write(&self.sources.session, &self.logger);
        self.publish(&mut state);
        Ok(())
    }

    pub fn cursor(&self, id: &str, at: u32) -> Result<(), String> {
        let mut state = self.running()?;
        if !state.notes.contains_key(id) {
            return Err(no_note(id));
        }
        if state.session.cursors.insert(id.to_owned(), at) != Some(at) {
            state.session.write(&self.sources.session, &self.logger);
        }
        Ok(())
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut state = self.running()?;
        if !state.notes.contains_key(id) {
            return Err(no_note(id));
        }
        if state.deleted.as_ref().is_some_and(|deleted| deleted.id == id) {
            return Ok(());
        }
        let before = self.trash_hidden(&mut state);
        state.deleted = Some(Deleted {
            id: id.to_owned(),
            tab: state.session.open.iter().position(|open| open == id),
            was_current: state.session.current.as_deref() == Some(id),
        });
        state.session.close(id);
        state.session.write(&self.sources.session, &self.logger);
        self.publish(&mut state);
        before
    }

    pub fn undo_delete(&self) -> Result<(), String> {
        let mut state = self.running()?;
        let Deleted { id, tab, was_current } = state.deleted.take().ok_or("no note was just deleted")?;
        if let Some(tab) = tab {
            let at = tab.min(state.session.open.len());
            state.session.open.insert(at, id.clone());
        }
        if was_current {
            state.session.show(&id);
        }
        state.session.write(&self.sources.session, &self.logger);
        self.publish(&mut state);
        Ok(())
    }

    pub fn trash_deleted(&self) -> Result<(), String> {
        let mut state = self.running()?;
        let trashed = self.trash_hidden(&mut state);
        state.session.write(&self.sources.session, &self.logger);
        self.publish(&mut state);
        trashed
    }

    fn trash_hidden(&self, state: &mut State) -> Result<(), String> {
        let Some(deleted) = state.deleted.take() else { return Ok(()) };
        let Some(Kept { note, .. }) = state.notes.get(&deleted.id) else { return Ok(()) };
        let file = note
            .file
            .as_ref()
            .filter(|file| !file.apart)
            .zip(self.folder.as_ref().ok())
            .and_then(|(file, folder)| file.path_in(folder));
        match self.trash_both(file.as_deref(), &self.store.path(&deleted.id)) {
            Ok(()) => {
                state.notes.remove(&deleted.id);
                state.behind.remove(&deleted.id);
                state.session.forget(&deleted.id);
                state.problems.trashing = None;
                Ok(())
            }
            Err(e) => {
                self.logger.warn(LOG_SOURCE, &format!("can't move note {} to the trash: {e}", deleted.id));
                let problem = self.cannot_write(&self.sources.trash);
                state.problems.trashing = Some(problem.clone());
                Err(problem)
            }
        }
    }

    fn trash_both(&self, file: Option<&Path>, soft: &Path) -> std::io::Result<()> {
        let file = file.map_or(Ok(None), |file| trash::put(&self.sources.trash, file))?;
        let moved = trash::put(&self.sources.trash, soft).map(drop);
        if moved.is_err()
            && let Some(Err(e)) = file.map(trash::Trashed::put_back)
        {
            self.logger.warn(LOG_SOURCE, &format!("can't take a note's file back out of the trash: {e}"));
        }
        moved
    }
}
