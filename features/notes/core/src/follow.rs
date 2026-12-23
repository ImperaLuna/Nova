use crate::files::{Found, look};
use crate::note::{Kept, Note, fingerprint};
use crate::{LOG_SOURCE, Notes, State};
use nova_base::lock;
use nova_inotify::Inotify;
use nova_watch::{Reporting, WatchPoints};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, mpsc};

impl Notes {
    pub(crate) fn watch(self: &Arc<Self>) {
        self.watch_folder(&self.store.folder, Self::store_changed);
        if let Ok(folder) = &self.folder {
            self.watch_folder(folder, Self::rescan);
        }
    }

    fn watch_folder(self: &Arc<Self>, folder: &Path, changed: fn(&Self)) {
        let watcher = match Inotify::new(nova_inotify::REPLACEMENTS) {
            Ok(watcher) => watcher,
            Err(e) => {
                let problem = format!("can't watch the notes ({e}); edits from other apps show after a restart");
                self.logger.warn(LOG_SOURCE, &problem);
                return;
            }
        };
        lock(&self.watchers).push(watcher.stopper());
        let folder = folder.to_owned();
        let points = move || {
            let mut points = WatchPoints::default();
            points.add_folder(&folder);
            points
        };
        let (sender, changes) = mpsc::channel();
        let reporting = Reporting { logger: Arc::clone(&self.logger), source: LOG_SOURCE, what: "note changes" };
        nova_watch::follow(watcher, points, sender, reporting);
        let notes = Arc::clone(self);
        std::thread::spawn(move || {
            while nova_watch::settled(&changes) {
                changed(&notes);
            }
        });
    }

    fn store_changed(&self) {
        let Ok(mut state) = self.running() else { return };
        let is_saved = |id: &String| state.notes.get(id).is_some_and(|kept| kept.summary.saved);
        let mut due: BTreeSet<String> = state.behind.iter().filter(|id| is_saved(id)).cloned().collect();
        for id in self.store.ids(&self.logger) {
            if !state.notes.contains_key(&id)
                && let Some(note) = self.store.read(&id, &self.logger)
            {
                state.notes.insert(id.clone(), Kept::from(note));
                due.insert(id);
            }
        }
        self.follow_files(&mut state, &due);
        self.publish(&mut state);
    }

    pub(crate) fn rescan(&self) {
        let Ok(mut state) = self.running() else { return };
        let every = state.notes.keys().cloned().collect();
        self.follow_files(&mut state, &every);
        self.publish(&mut state);
    }

    fn follow_files(&self, state: &mut State, due: &BTreeSet<String>) {
        let Ok(folder) = &self.folder else { return };
        let mut changed = Vec::new();
        for id in due {
            state.behind.remove(id);
            let Some(kept) = state.notes.get(id) else { continue };
            let Some(file) = &kept.note.file else { continue };
            let Some(path) = file.path_in(folder) else { continue };
            if state.deleted.as_ref().is_some_and(|deleted| deleted.id == *id) {
                state.behind.insert(id.clone());
                continue;
            }
            match look(&path, &file.holds) {
                Found::Same => {}
                Found::Changed(_) | Found::Foreign if !kept.summary.saved => {
                    state.behind.insert(id.clone());
                }
                Found::Unknown => {
                    state.behind.insert(id.clone());
                }
                found => changed.push(taking(kept.note.clone(), found)),
            }
        }
        for note in changed {
            let id = note.id.clone();
            if let Err(problem) = self.commit(state, note) {
                self.logger.warn(LOG_SOURCE, &format!("can't follow a note's file: {problem}"));
                state.behind.insert(id);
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
