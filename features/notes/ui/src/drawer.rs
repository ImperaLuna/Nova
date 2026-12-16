use crate::NAME;
use crate::notebook::Notebook;
use gpui::{AppContext, Context, Entity, FocusHandle, KeyDownEvent, ScrollHandle, Subscription, Task, Window};
use nova_look::{FieldEvent, TextArea, TextField};
use nova_notes_api::{Command, NOTE_SEARCH_MAX_CHARS, NOTE_TITLE_MAX_CHARS, Notes};
use nova_stage::{Screen, Stage};
use nova_ui_client::Daemon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Search,
    Title,
    Text,
    Note,
}

pub struct Drawer {
    pub(crate) screen: Screen,
    pub(crate) focus: FocusHandle,
    pub(crate) notebook: Entity<Notebook>,
    pub(crate) search: Entity<TextField>,
    pub(crate) title: Entity<TextField>,
    pub(crate) area: Entity<TextArea>,
    pub(crate) query: String,
    pub(crate) found: Option<Vec<String>>,
    pub(crate) scroll: f32,
    pub(crate) tab_scroll: ScrollHandle,
    pub(crate) open: bool,
    current: Option<String>,
    bound: Option<String>,
    current_tab: Option<(usize, usize, String)>,
    pub(crate) reveal_tab: Option<usize>,
    wants: Option<Target>,
    searching: Option<Task<()>>,
    _followed: Vec<Subscription>,
}

impl Drawer {
    pub fn new(screen: &Screen, cx: &mut Context<Self>) -> Self {
        let notebook = Notebook::shared(cx);
        let search = cx.new(|cx| {
            let mut field = TextField::new(cx).max_chars(NOTE_SEARCH_MAX_CHARS);
            field.set_placeholder("Search notes", cx);
            field
        });
        let title = cx.new(|cx| {
            let mut field = TextField::new(cx).max_chars(NOTE_TITLE_MAX_CHARS);
            field.set_placeholder("Title", cx);
            field
        });
        let area = cx.new(|cx| {
            let mut area = TextArea::new(cx);
            area.set_placeholder("Write or paste", cx);
            area
        });
        let mut followed = vec![
            cx.observe(&notebook, |drawer, _, cx| drawer.notebook_changed(cx)),
            cx.subscribe(&search, |drawer, _, _: &FieldEvent, cx| drawer.searched(cx)),
            cx.subscribe(&title, |drawer, _, _: &FieldEvent, cx| drawer.titled(cx)),
        ];
        followed.extend(Stage::observe_panels(cx, |drawer, cx| drawer.follow_stage(cx)));
        Self {
            screen: screen.clone(),
            focus: cx.focus_handle(),
            notebook,
            search,
            title,
            area,
            query: String::new(),
            found: None,
            scroll: 0.0,
            tab_scroll: ScrollHandle::new(),
            open: false,
            current: None,
            bound: None,
            current_tab: None,
            reveal_tab: None,
            wants: None,
            searching: None,
            _followed: followed,
        }
    }

    pub(crate) fn notes<'a>(&self, cx: &'a gpui::App) -> Option<&'a Notes> {
        self.notebook.read(cx).notes(cx)
    }

    pub(crate) fn note_in_view(&self) -> Option<&str> {
        self.current.as_deref().filter(|_| self.query.is_empty())
    }

    pub(crate) fn is_bound(&self, id: &str) -> bool {
        self.bound.as_deref() == Some(id)
    }

    fn follow_stage(&mut self, cx: &mut Context<Self>) {
        let open = Stage::is_open(NAME, self.screen.id, cx);
        if open == self.open {
            return;
        }
        self.open = open;
        if !open {
            self.wants = None;
            self.notebook.update(cx, |notebook, cx| notebook.send_all(cx));
            self.forget_deleted(cx);
            return;
        }
        self.search.update(cx, |field, cx| field.set_text("", cx));
        self.clear_search();
        self.current = None;
        self.sync(cx);
        self.wants = Some(if self.current.is_some() { Target::Note } else { Target::Search });
        cx.notify();
    }

    fn notebook_changed(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let before = self.current.clone();
        self.sync(cx);
        if before != self.current {
            self.wants = Some(if self.current.is_some() { Target::Note } else { Target::Search });
        }
        if !self.query.is_empty() {
            self.ask(cx);
        }
        cx.notify();
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let notes = self.notes(cx);
        let current = notes.and_then(|notes| notes.current.clone());
        let tab = notes.zip(current.as_ref()).and_then(|(notes, id)| {
            let at = notes.open.iter().position(|open| open == id)?;
            let name = notes.notes.iter().find(|note| note.id == *id)?.name.clone();
            Some((at, notes.open.len(), name))
        });
        if tab != self.current_tab || current != self.current {
            self.reveal_tab = tab.as_ref().map(|(at, _, _)| *at);
            self.current_tab = tab;
        }
        self.current = current;
        let Some(id) = self.current.clone() else {
            self.bound = None;
            return;
        };
        let found = {
            let notebook = self.notebook.read(cx);
            notebook.document(&id).zip(notebook.title(&id).map(str::to_owned))
        };
        let Some((document, title)) = found else {
            self.bound = None;
            self.notebook.update(cx, |notebook, cx| notebook.load(&id, cx));
            return;
        };
        self.bound = Some(id);
        self.area.update(cx, |area, cx| area.set_document(Some(document), cx));
        if self.title.read(cx).text() != title {
            self.title.update(cx, |field, cx| field.set_text(&title, cx));
        }
    }

    fn titled(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.bound.clone() else { return };
        let title = self.title.read(cx).text().to_owned();
        self.notebook.update(cx, |notebook, cx| notebook.set_title(&id, &title, cx));
    }

    fn searched(&mut self, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text().to_owned();
        if text == self.query {
            return;
        }
        self.query = text;
        self.scroll = 0.0;
        if self.query.is_empty() {
            self.clear_search();
        } else {
            self.forget_deleted(cx);
            self.ask(cx);
        }
        cx.notify();
    }

    fn clear_search(&mut self) {
        self.query.clear();
        self.found = None;
        self.searching = None;
        self.scroll = 0.0;
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let answer = Daemon::call::<Vec<String>>(Command::SearchNotes { query: self.query.clone() }, cx);
        self.searching = Some(cx.spawn(async move |drawer, cx| {
            let found = match answer.await {
                Ok(found) => found,
                Err(refusal) => {
                    eprintln!("WARN nova-ui: notes search: {refusal}");
                    Vec::new()
                }
            };
            let _ = drawer.update(cx, |drawer, cx| {
                drawer.found = Some(found);
                cx.notify();
            });
        }));
    }

    pub(crate) fn forget_deleted(&self, cx: &mut Context<Self>) {
        if self.notes(cx).is_some_and(|notes| notes.deleted.is_some()) {
            Daemon::send(Command::TrashDeletedNote, cx);
        }
    }

    fn leave_search(&mut self, cx: &mut Context<Self>) {
        self.search.update(cx, |field, cx| field.set_text("", cx));
        self.clear_search();
        cx.notify();
    }

    pub(crate) fn create(&mut self, cx: &mut Context<Self>) {
        self.forget_deleted(cx);
        self.leave_search(cx);
        self.notebook.update(cx, |notebook, cx| notebook.send_all(cx));
        let blank = self.current.as_deref().is_some_and(|id| self.notebook.read(cx).is_blank(id, cx));
        if blank {
            self.wants = Some(Target::Title);
            return;
        }
        match self.current.clone() {
            Some(id) => self.then(&id, Command::CreateNote, cx),
            None => Daemon::send(Command::CreateNote, cx),
        }
    }

    pub(crate) fn pick(&mut self, id: &str, cx: &mut Context<Self>) {
        self.forget_deleted(cx);
        self.leave_search(cx);
        if self.current.as_deref() == Some(id) {
            self.wants = Some(Target::Note);
            return;
        }
        self.notebook.update(cx, |notebook, cx| notebook.send_all(cx));
        Daemon::send(Command::OpenNote { id: id.to_owned() }, cx);
    }

    pub(crate) fn close(&mut self, id: &str, cx: &mut Context<Self>) {
        self.forget_deleted(cx);
        self.then(id, Command::CloseNote { id: id.to_owned() }, cx);
    }

    pub(crate) fn save(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.note_in_view().map(str::to_owned) else { return };
        self.forget_deleted(cx);
        self.then(&id, Command::SaveNote { id: id.clone() }, cx);
    }

    pub(crate) fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        self.then(id, Command::DeleteNote { id: id.to_owned() }, cx);
    }

    pub(crate) fn change(&mut self, command: Command, cx: &mut Context<Self>) {
        self.forget_deleted(cx);
        Daemon::send(command, cx);
    }

    pub(crate) fn undo_delete(&mut self, cx: &mut Context<Self>) {
        self.leave_search(cx);
        Daemon::send(Command::UndoDeleteNote, cx);
    }

    fn then(&self, id: &str, command: Command, cx: &mut Context<Self>) {
        self.notebook.update(cx, |notebook, cx| notebook.then(id, command, cx));
    }

    pub(crate) fn key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.control && stroke.key == "s" {
            self.save(cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn search_key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && !self.query.is_empty() {
            self.leave_search(cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn title_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event.keystroke.key.as_str(), "enter" | "down" | "tab") {
            let focus = self.area.read(cx).focus_handle();
            window.focus(&focus, cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn place_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wanted) = self.wants else { return };
        let note = self.note_in_view();
        let ready = note.is_some_and(|id| self.is_bound(id));
        let target = match (wanted, note) {
            (Target::Search, _) | (_, None) => Target::Search,
            (_, Some(_)) if !ready => return,
            (Target::Note, Some(id)) if self.notebook.read(cx).is_blank(id, cx) => Target::Title,
            (Target::Note, Some(_)) => Target::Text,
            (other, Some(_)) => other,
        };
        self.wants = None;
        let focus = match target {
            Target::Search => self.search.read(cx).focus_handle(),
            Target::Title => self.title.read(cx).focus_handle(),
            Target::Text | Target::Note => self.area.read(cx).focus_handle(),
        };
        cx.defer_in(window, move |_, window, cx| {
            window.focus(&focus, cx);
            cx.notify();
        });
    }
}
