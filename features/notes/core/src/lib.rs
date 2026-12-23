mod edit;
mod files;
mod follow;
mod note;
mod session;
mod store;
mod tabs;
#[cfg(test)]
mod tests;
mod trash;

use edit::{Edited, Unfinished};
use note::{Kept, Note, SavedAs};
use nova_base::{lock, state_file};
use nova_hub::{ClientId, Hub};
use nova_log::Logger;
use nova_notes_api::{
    DeletedNote, EditedNote, Event, NOTE_COLORS, NOTE_SEARCH_MAX_CHARS, NOTE_TITLE_MAX_CHARS, NoteEdit, NoteSummary,
    NoteText,
};
use serde::Deserialize;
use session::Session;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use store::Store;
use tabs::Deleted;

pub const FEATURE_ID: &str = "notes";
const LOG_SOURCE: &str = "notes";
const FOLDER_NAME: &str = "Notes";
const SESSION_FILE: &str = "session.json";
const TRASH: &str = "Trash";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct NotesConfig {
    #[serde(default)]
    pub folder: Option<String>,
}

impl NotesConfig {
    pub fn folder(&self) -> Result<PathBuf, String> {
        nova_settings::folder(FEATURE_ID, self.folder.as_deref(), || {
            nova_paths::user_dir("DOCUMENTS", "Documents").join(FOLDER_NAME)
        })
    }
}

#[derive(Debug, Clone)]
pub struct Sources {
    pub notes: PathBuf,
    pub session: PathBuf,
    pub trash: PathBuf,
    pub home: Option<PathBuf>,
    remove: fn(&Path) -> std::io::Result<()>,
}

impl Sources {
    pub fn new(state_dir: &Path, data_home: &Path, home: Option<PathBuf>) -> Self {
        Self {
            notes: data_home.join("nova").join(FEATURE_ID),
            session: state_dir.join(FEATURE_ID).join(SESSION_FILE),
            trash: data_home.join(TRASH),
            home,
            remove: files::remove,
        }
    }
}

pub struct Notes {
    store: Store,
    sources: Sources,
    folder: Result<PathBuf, String>,
    hub: Arc<Hub>,
    logger: Arc<Logger>,
    state: Mutex<State>,
    watchers: Mutex<Vec<nova_inotify::Stopper>>,
}

#[derive(Default)]
struct State {
    notes: BTreeMap<String, Kept>,
    behind: BTreeSet<String>,
    session: Session,
    deleted: Option<Deleted>,
    unfinished: Option<Unfinished>,
    problems: Problems,
    sent: Option<nova_notes_api::Notes>,
    stopped: bool,
}

#[derive(Default)]
struct Problems {
    keeping: Option<String>,
    saving: Option<String>,
    trashing: Option<String>,
}

impl Problems {
    fn shown(&self) -> Option<String> {
        self.keeping.as_ref().or(self.saving.as_ref()).or(self.trashing.as_ref()).cloned()
    }
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn no_note(id: &str) -> String {
    format!("there's no note {id:?}")
}

impl Notes {
    pub fn start(sources: Sources, folder: Result<PathBuf, String>, hub: Arc<Hub>, logger: Arc<Logger>) -> Arc<Self> {
        if let Err(problem) = &folder {
            logger.warn(LOG_SOURCE, &format!("notes can't be saved as files: {problem}"));
        }
        let notes = Arc::new(Self {
            store: Store { folder: sources.notes.clone() },
            sources,
            folder,
            hub,
            logger,
            state: Mutex::default(),
            watchers: Mutex::default(),
        });
        notes.watch();
        notes.load();
        notes
    }

    fn load(&self) {
        let mut state = lock(&self.state);
        let ids = self.store.ids(&self.logger);
        let read = ids.into_iter().filter_map(|id| self.store.read(&id, &self.logger).map(|note| (id, note)));
        state.notes = read.map(|(id, note)| (id, Kept::from(note))).collect();
        let session = Session::read(&self.sources.session, |id| state.notes.contains_key(id), &self.logger);
        state.session = session;
        drop(state);
        self.rescan();
    }

    pub fn stop(&self) {
        lock(&self.state).stopped = true;
        for watcher in lock(&self.watchers).drain(..) {
            watcher.stop();
        }
    }

    fn running(&self) -> Result<MutexGuard<'_, State>, String> {
        let state = lock(&self.state);
        if state.stopped { Err("notes have stopped".into()) } else { Ok(state) }
    }

    pub fn send_state(&self, client: ClientId) {
        let state = lock(&self.state);
        self.hub.send_to(client, &Event::Notes(snapshot(&state)));
    }

    fn publish(&self, state: &mut State) {
        let notes = snapshot(state);
        if state.sent.as_ref() != Some(&notes) {
            self.hub.publish(&Event::Notes(notes.clone()));
            state.sent = Some(notes);
        }
    }

    fn shown(&self, path: &Path) -> String {
        match self.sources.home.as_ref().and_then(|home| path.strip_prefix(home).ok()) {
            Some(rest) => format!("~/{}", rest.display()),
            None => path.display().to_string(),
        }
    }

    fn cannot_write(&self, folder: &Path) -> String {
        format!("Cannot write to {}", self.shown(folder))
    }

    fn commit(&self, state: &mut State, note: Note) -> Result<(), String> {
        match self.store.write(&note) {
            Ok(()) => {
                state.problems.keeping = None;
                state.notes.insert(note.id.clone(), Kept::from(note));
                Ok(())
            }
            Err(e) => {
                self.logger.warn(LOG_SOURCE, &format!("can't keep note {}: {e}", note.id));
                let problem = self.cannot_write(&self.store.folder);
                state.problems.keeping = Some(problem.clone());
                Err(problem)
            }
        }
    }

    fn change(&self, id: &str, change: impl FnOnce(&mut Note)) -> Result<(), String> {
        let mut state = self.running()?;
        let mut note = state.notes.get(id).ok_or_else(|| no_note(id))?.note.clone();
        change(&mut note);
        let kept = self.commit(&mut state, note);
        self.publish(&mut state);
        kept
    }

    pub fn read(&self, id: &str) -> Result<NoteText, String> {
        let state = self.running()?;
        let kept = state.notes.get(id).ok_or_else(|| no_note(id))?;
        let text = kept.note.text.clone();
        let end = u32::try_from(text.len()).unwrap_or(u32::MAX);
        let cursor = state.session.cursors.get(id).map_or(end, |cursor| (*cursor).min(end));
        Ok(NoteText { revision: kept.note.revision, saved: kept.summary.saved, cursor, text })
    }

    pub fn edit(&self, edit: &NoteEdit) -> Result<EditedNote, String> {
        let mut state = self.running()?;
        let unfinished = state.unfinished.take_if(|unfinished| unfinished.id == edit.id);
        let before = &state.notes.get(&edit.id).ok_or_else(|| no_note(&edit.id))?.note;
        let text = match edit::apply(before, unfinished, edit)? {
            Edited::Whole(text) => text,
            Edited::Unfinished(unfinished) => {
                state.unfinished = Some(unfinished);
                return Ok(EditedNote { revision: edit.revision });
            }
        };
        let mut note = before.clone();
        note.text = text;
        note.revision += 1;
        note.changed = now();
        if let Some(file) = &mut note.file {
            file.apart |= edit.apart;
        }
        let revision = note.revision;
        let kept = self.commit(&mut state, note);
        self.publish(&mut state);
        kept.map(|()| EditedNote { revision })
    }

    pub fn title(&self, id: &str, title: &str) -> Result<(), String> {
        if title.chars().count() > NOTE_TITLE_MAX_CHARS || title.chars().any(char::is_control) {
            return Err(format!("a title is one line of at most {NOTE_TITLE_MAX_CHARS} characters"));
        }
        self.change(id, |note| {
            if note.title != title {
                title.clone_into(&mut note.title);
                note.changed = now();
            }
        })
    }

    pub fn pin(&self, id: &str, pinned: bool) -> Result<(), String> {
        self.change(id, |note| note.pinned = pinned)
    }

    pub fn color(&self, id: &str, color: u8) -> Result<(), String> {
        if color >= NOTE_COLORS {
            return Err(format!("there are {NOTE_COLORS} note colors, from 0"));
        }
        self.change(id, |note| note.color = color)
    }

    pub fn save(&self, id: &str) -> Result<(), String> {
        let mut state = self.running()?;
        let note = state.notes.get(id).ok_or_else(|| no_note(id))?.note.clone();
        if note.is_blank() {
            return Ok(());
        }
        let saved = self.folder.as_ref().map_err(Clone::clone).and_then(|folder| {
            files::save(&note, folder).map_err(|e| {
                self.logger.warn(LOG_SOURCE, &format!("can't save a note to {}: {e}", folder.display()));
                self.cannot_write(folder)
            })
        });
        let result = saved.and_then(|file| {
            state.problems.saving = None;
            let recorded = self.record(&mut state, &note, &file);
            let finished = self.finish(note.file.as_ref(), &file);
            recorded.and(finished)
        });
        if let Err(problem) = &result
            && state.problems.keeping.is_none()
        {
            state.problems.saving = Some(problem.clone());
        }
        self.publish(&mut state);
        result
    }

    fn record(&self, state: &mut State, owner: &Note, placed: &SavedAs) -> Result<(), String> {
        let stale = others_naming(state, &owner.id, placed);
        let owner = Note { file: Some(placed.clone()), ..owner.clone() };
        let mut recorded = Ok(());
        for note in std::iter::once(owner).chain(stale) {
            let kept = self.commit(state, note.clone());
            if kept.is_err() {
                state.notes.insert(note.id.clone(), Kept::from(note));
            }
            recorded = recorded.and(kept);
        }
        recorded
    }

    fn finish(&self, before: Option<&SavedAs>, placed: &SavedAs) -> Result<(), String> {
        state_file::sync_folder_of(&placed.folder.join(&placed.name)).map_err(|e| {
            self.logger.warn(LOG_SOURCE, &format!("can't sync {}: {e}", placed.folder.display()));
            self.cannot_write(&placed.folder)
        })?;
        let Some(old) = before.and_then(|before| files::left_behind(before, placed)) else { return Ok(()) };
        (self.sources.remove)(&old).map_err(|e| {
            self.logger.warn(LOG_SOURCE, &format!("can't remove {}: {e}", old.display()));
            format!("Cannot remove {}", self.shown(&old))
        })
    }

    pub fn search(&self, query: &str) -> Result<Vec<String>, String> {
        if query.chars().count() > NOTE_SEARCH_MAX_CHARS {
            return Err(format!("a search is at most {NOTE_SEARCH_MAX_CHARS} characters"));
        }
        let wanted = query.to_lowercase();
        let state = self.running()?;
        let holds = |text: &str| text.to_lowercase().contains(&wanted);
        Ok(ordered(&state)
            .into_iter()
            .filter(|kept| holds(&kept.note.title) || holds(&kept.note.text))
            .map(|kept| kept.note.id.clone())
            .collect())
    }
}

fn others_naming(state: &State, owner: &str, placed: &SavedAs) -> Vec<Note> {
    let names_it = |file: &SavedAs| file.folder == placed.folder && file.name == placed.name;
    state
        .notes
        .values()
        .filter(|kept| kept.note.id != owner && kept.note.file.as_ref().is_some_and(names_it))
        .map(|kept| Note { file: None, ..kept.note.clone() })
        .collect()
}

fn ordered(state: &State) -> Vec<&Kept> {
    let hidden = state.deleted.as_ref().map(|deleted| deleted.id.as_str());
    let mut notes: Vec<&Kept> = state.notes.values().filter(|kept| Some(kept.note.id.as_str()) != hidden).collect();
    let order = |summary: &NoteSummary| (std::cmp::Reverse(summary.pinned), std::cmp::Reverse(summary.changed));
    notes.sort_by(|a, b| order(&a.summary).cmp(&order(&b.summary)).then_with(|| b.note.id.cmp(&a.note.id)));
    notes
}

fn snapshot(state: &State) -> nova_notes_api::Notes {
    let deleted = state.deleted.as_ref().and_then(|deleted| state.notes.get(&deleted.id));
    nova_notes_api::Notes {
        notes: ordered(state).into_iter().map(|kept| kept.summary.clone()).collect(),
        open: state.session.open.clone(),
        current: state.session.current.clone(),
        deleted: deleted.map(|kept| DeletedNote { id: kept.note.id.clone(), name: kept.summary.name.clone() }),
        problem: state.problems.shown(),
    }
}
