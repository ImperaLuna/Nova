use crate::files::{Found, look};
use crate::note::{Kept, Note, fingerprint};
use crate::{LOG_SOURCE, Notes, State};
use nova_base::lock;
use nova_inotify::Inotify;
use nova_watch::{Reporting, WatchPoints};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

impl Notes {
    pub(crate) fn watch(self: &Arc<Self>) {
        let watcher = match Inotify::new(nova_inotify::REPLACEMENTS) {
            Ok(watcher) => watcher,
            Err(e) => {
                let problem = format!("can't watch the notes ({e}); edits from other apps show after a restart");
                self.logger.warn(LOG_SOURCE, &problem);
                return;
            }
        };
        *lock(&self.watcher) = Some(watcher.stopper());
        let folders: Vec<PathBuf> =
            std::iter::once(self.store.folder.clone()).chain(self.folder.as_ref().ok().cloned()).collect();
        let points = move || {
            let mut points = WatchPoints::default();
            for folder in &folders {
                points.add_folder(folder);
            }
            points
        };
        let (changed, changes) = mpsc::channel();
        let reporting = Reporting { logger: Arc::clone(&self.logger), source: LOG_SOURCE, what: "note changes" };
        nova_watch::follow(watcher, points, changed, reporting);
        let notes = Arc::clone(self);
        std::thread::spawn(move || {
            while nova_watch::settled(&changes) {
                notes.rescan();
            }
        });
    }

    pub(crate) fn rescan(&self) {
        let Ok(mut state) = self.running() else { return };
        for id in self.store.ids(&self.logger) {
            if !state.notes.contains_key(&id)
                && let Some(note) = self.store.read(&id, &self.logger)
            {
                state.notes.insert(id, Kept::from(note));
            }
        }
        self.follow_files(&mut state);
        self.publish(&mut state);
    }

    fn follow_files(&self, state: &mut State) {
        let Ok(folder) = &self.folder else { return };
        let mut changed = Vec::new();
        for (id, kept) in &state.notes {
            let hidden = state.deleted.as_ref().is_some_and(|deleted| deleted.id == *id);
            let Some(file) = kept.note.file.as_ref().filter(|_| !hidden) else { continue };
            let Some(path) = file.path_in(folder) else { continue };
            let saved = kept.summary.saved;
            let found = look(&path, &file.holds);
            let leaves_it = match found {
                Found::Same | Found::Unknown => true,
                Found::Changed(_) | Found::Foreign => !saved,
                Found::Missing => false,
            };
            if !leaves_it {
                changed.push(taking(kept.note.clone(), found));
            }
        }
        for note in changed {
            if let Err(problem) = self.commit(state, note) {
                self.logger.warn(LOG_SOURCE, &format!("can't follow a note's file: {problem}"));
            }
        }
    }
}

fn taking(mut note: Note, found: Found) -> Note {
    match (found, &mut note.file) {
        (Found::Changed(text), Some(file)) => {
            file.holds = fingerprint(&text);
            note.text = text;
            note.revision += 1;
            note.changed = crate::now();
            let stem = crate::files::stem(&note);
            if let Some(file) = &mut note.file {
                file.stem = stem;
            }
        }
        (Found::Foreign, Some(file)) => file.apart = true,
        (Found::Missing, _) => note.file = None,
        _ => {}
    }
    note
}
