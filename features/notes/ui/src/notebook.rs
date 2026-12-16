use crate::sync::{Change, changes};
use crate::tokens::{RETRY_FIRST, RETRY_MOST, SOFT_SAVE_AT_LEAST, SOFT_SAVE_PAUSE};
use gpui::{App, AppContext, AsyncApp, Context, Entity, Global, Subscription, Task, WeakEntity};
use nova_look::{Document, DocumentEvent};
use nova_notes_api::{Command, EditedNote, Event, NOTE_MAX_BYTES, NoteEdit, NoteText, Notes, TOPIC};
use nova_ui_client::{Daemon, Live, Refusal};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

struct Shared(Entity<Notebook>);

impl Global for Shared {}

struct Sheet {
    document: Entity<Document>,
    title: String,
    sent_title: String,
    synced: String,
    revision: u64,
    sent_cursor: usize,
    edited: bool,
    apart: bool,
    stale: bool,
    waiting_since: Option<Instant>,
    retry: Duration,
    later: Option<Task<()>>,
    sending: Option<Task<()>>,
    after: Vec<Command>,
    _events: Subscription,
}

impl Sheet {
    fn unsent(&self) -> bool {
        self.edited || self.title != self.sent_title
    }
}

struct Outgoing {
    text: Option<String>,
    changes: Vec<Change>,
    revision: u64,
    apart: bool,
    title: Option<String>,
    cursor: Option<usize>,
}

enum Job {
    Read,
    Send(Outgoing),
}

pub struct Notebook {
    live: Entity<Live<Notes>>,
    sheets: HashMap<String, Sheet>,
    loading: HashSet<String>,
    connected: bool,
    pub refused: bool,
    _followed: Vec<Subscription>,
}

impl Notebook {
    pub fn shared(cx: &mut App) -> Entity<Self> {
        if let Some(Shared(notebook)) = cx.try_global::<Shared>() {
            return notebook.clone();
        }
        let notebook = cx.new(Self::new);
        cx.set_global(Shared(notebook.clone()));
        notebook
    }

    fn new(cx: &mut Context<Self>) -> Self {
        let live = Live::follow(TOPIC, cx, |Event::Notes(notes)| Some(notes));
        let mut followed = vec![cx.observe(&live, |notebook, _, cx| notebook.notes_changed(cx))];
        let connection = Daemon::connection(cx);
        let connected = connection.as_ref().is_some_and(|connection| connection.read(cx).is_connected());
        followed.extend(connection.map(|connection| {
            cx.observe(&connection, |notebook, connection, cx| {
                let connected = connection.read(cx).is_connected();
                notebook.connection_changed(connected, cx);
            })
        }));
        Self { live, sheets: HashMap::new(), loading: HashSet::new(), connected, refused: false, _followed: followed }
    }

    pub fn notes<'a>(&self, cx: &'a App) -> Option<&'a Notes> {
        self.live.read(cx).get()
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    pub fn document(&self, id: &str) -> Option<Entity<Document>> {
        self.sheets.get(id).map(|sheet| sheet.document.clone())
    }

    pub fn title(&self, id: &str) -> Option<&str> {
        self.sheets.get(id).map(|sheet| sheet.title.as_str())
    }

    pub fn has_unsent(&self, id: &str) -> bool {
        self.sheets.get(id).is_some_and(Sheet::unsent)
    }

    pub fn is_blank(&self, id: &str, cx: &App) -> bool {
        self.sheets.get(id).is_some_and(|sheet| sheet.title.is_empty() && sheet.document.read(cx).text().is_empty())
    }

    pub fn load(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.sheets.contains_key(id) || !self.connected || !self.loading.insert(id.to_owned()) {
            return;
        }
        let answer = Daemon::call::<NoteText>(Command::ReadNote { id: id.to_owned() }, cx);
        let id = id.to_owned();
        cx.spawn(async move |notebook, cx| {
            let read = answer.await;
            let _ = notebook.update(cx, |notebook, cx| notebook.loaded(id, read, cx));
        })
        .detach();
    }

    fn loaded(&mut self, id: String, read: Result<NoteText, Refusal>, cx: &mut Context<Self>) {
        self.loading.remove(&id);
        let read = match read {
            Ok(read) => read,
            Err(refusal) => {
                eprintln!("WARN nova-ui: can't read a note: {refusal}");
                return;
            }
        };
        let title = self.summary_title(&id, cx).unwrap_or_default();
        let NoteText { text, revision, cursor, .. } = read;
        let document = cx.new(|_| Document::new(&text, cursor as usize, NOTE_MAX_BYTES));
        let changed = id.clone();
        let events = cx.subscribe(&document, move |notebook, _, event: &DocumentEvent, cx| {
            notebook.document_changed(&changed, *event, cx);
        });
        let sheet = Sheet {
            sent_cursor: document.read(cx).cursor(),
            document,
            sent_title: title.clone(),
            title,
            synced: text,
            revision,
            edited: false,
            apart: false,
            stale: false,
            waiting_since: None,
            retry: RETRY_FIRST,
            later: None,
            sending: None,
            after: Vec::new(),
            _events: events,
        };
        self.sheets.insert(id, sheet);
        cx.notify();
    }

    fn summary_title(&self, id: &str, cx: &App) -> Option<String> {
        self.notes(cx)?.notes.iter().find(|note| note.id == id).map(|note| note.title.clone())
    }

    fn document_changed(&mut self, id: &str, event: DocumentEvent, cx: &mut Context<Self>) {
        match event {
            DocumentEvent::Refused => {
                self.refused = true;
                cx.notify();
                return;
            }
            DocumentEvent::Changed => {
                let cleared = std::mem::take(&mut self.refused);
                let Some(sheet) = self.sheets.get_mut(id) else { return };
                if !std::mem::replace(&mut sheet.edited, true) || cleared {
                    cx.notify();
                }
            }
            DocumentEvent::Moved => {}
        }
        self.send_soon(id, cx);
    }

    pub fn set_title(&mut self, id: &str, title: &str, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        if sheet.title != title {
            title.clone_into(&mut sheet.title);
            cx.notify();
            self.send_soon(id, cx);
        }
    }

    fn send_soon(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        let waited = sheet.waiting_since.get_or_insert_with(Instant::now).elapsed();
        if waited >= SOFT_SAVE_AT_LEAST {
            self.send_now(id, cx);
            return;
        }
        let wait = SOFT_SAVE_PAUSE.min(SOFT_SAVE_AT_LEAST - waited);
        sheet.later = Some(Self::send_after(id.to_owned(), wait, cx));
    }

    fn send_after(id: String, wait: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |notebook, cx| {
            cx.background_executor().timer(wait).await;
            let _ = notebook.update(cx, |notebook, cx| notebook.send_now(&id, cx));
        })
    }

    pub fn send_all(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.sheets.keys().cloned().collect();
        for id in ids {
            self.send_now(&id, cx);
        }
    }

    pub fn then(&mut self, id: &str, command: Command, cx: &mut Context<Self>) {
        match self.sheets.get_mut(id) {
            Some(sheet) => {
                sheet.after.push(command);
                self.send_now(id, cx);
            }
            None => Daemon::send(command, cx),
        }
    }

    fn send_now(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        sheet.waiting_since = None;
        if !self.connected || sheet.sending.is_some() {
            return;
        }
        let id = id.to_owned();
        sheet.sending = Some(cx.spawn(async move |notebook, cx| {
            let result = send_until_even(&notebook, &id, cx).await;
            let _ = notebook.update(cx, |notebook, cx| notebook.sent(&id, result, cx));
        }));
    }

    fn next_job(&self, id: &str, cx: &App) -> Option<Job> {
        let sheet = self.sheets.get(id)?;
        if sheet.stale {
            return Some(Job::Read);
        }
        let document = sheet.document.read(cx);
        let changes = if sheet.edited { changes(&sheet.synced, document.text()) } else { Vec::new() };
        let title = (sheet.title != sheet.sent_title).then(|| sheet.title.clone());
        let cursor = (document.cursor() != sheet.sent_cursor).then(|| document.cursor());
        let text = sheet.edited.then(|| document.text().to_owned());
        if text.is_none() && title.is_none() && cursor.is_none() {
            return None;
        }
        Some(Job::Send(Outgoing { text, changes, revision: sheet.revision, apart: sheet.apart, title, cursor }))
    }

    fn took(&mut self, id: &str, outgoing: Outgoing, revision: u64, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        if let Some(text) = outgoing.text {
            sheet.edited = sheet.document.read(cx).text() != text;
            sheet.synced = text;
            if !outgoing.changes.is_empty() {
                sheet.apart = false;
            }
        }
        sheet.revision = revision;
        if let Some(title) = outgoing.title {
            sheet.sent_title = title;
        }
        if let Some(cursor) = outgoing.cursor {
            sheet.sent_cursor = cursor;
        }
        cx.notify();
    }

    fn reread(&mut self, id: &str, read: NoteText, cx: &mut Context<Self>) {
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        sheet.stale = false;
        if sheet.edited {
            sheet.apart |= read.saved && read.text != sheet.synced;
        } else if sheet.document.read(cx).text() != read.text {
            sheet.document.update(cx, |document, cx| document.follow(&read.text, cx));
        }
        sheet.synced = read.text;
        sheet.revision = read.revision;
        cx.notify();
    }

    fn sent(&mut self, id: &str, result: Result<(), Refusal>, cx: &mut Context<Self>) {
        let known = self.notes(cx).is_some_and(|notes| {
            notes.notes.iter().any(|note| note.id == id) || notes.deleted.as_ref().is_some_and(|gone| gone.id == id)
        });
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        sheet.sending = None;
        match result {
            Ok(()) => {
                sheet.retry = RETRY_FIRST;
                for command in sheet.after.split_off(0) {
                    Daemon::send(command, cx);
                }
                self.follow_summary(id, cx);
            }
            Err(refusal) => {
                eprintln!("WARN nova-ui: can't soft save a note: {refusal}");
                if self.connected && known {
                    let wait = sheet.retry;
                    sheet.retry = (wait * 2).min(RETRY_MOST);
                    sheet.later = Some(Self::send_after(id.to_owned(), wait, cx));
                }
            }
        }
        cx.notify();
    }

    fn follow_summary(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(summary) = self.notes(cx).and_then(|notes| notes.notes.iter().find(|note| note.id == id)) else {
            return;
        };
        let (revision, title) = (summary.revision, summary.title.clone());
        let Some(sheet) = self.sheets.get_mut(id) else { return };
        if sheet.sending.is_some() {
            return;
        }
        if sheet.title == sheet.sent_title && sheet.title != title {
            sheet.title.clone_from(&title);
            sheet.sent_title = title;
        }
        if revision > sheet.revision {
            sheet.stale = true;
            self.send_now(id, cx);
        }
    }

    fn notes_changed(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self.sheets.keys().cloned().collect();
        for id in &ids {
            self.follow_summary(id, cx);
        }
        if let Some(notes) = self.live.read(cx).get() {
            let known = |id: &String| {
                notes.notes.iter().any(|note| note.id == *id)
                    || notes.deleted.as_ref().is_some_and(|deleted| deleted.id == *id)
            };
            self.sheets.retain(|id, sheet| sheet.unsent() || sheet.sending.is_some() || known(id));
        }
        cx.notify();
    }

    fn connection_changed(&mut self, connected: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.connected, connected) == connected {
            return;
        }
        if connected {
            for sheet in self.sheets.values_mut() {
                sheet.stale = true;
            }
            self.send_all(cx);
        }
        cx.notify();
    }
}

async fn send_until_even(notebook: &WeakEntity<Notebook>, id: &str, cx: &mut AsyncApp) -> Result<(), Refusal> {
    loop {
        let job = notebook.update(cx, |notebook, cx| notebook.next_job(id, cx)).map_err(|_| Refusal::NotConnected)?;
        match job {
            None => return Ok(()),
            Some(Job::Read) => {
                let read = read_note(notebook, id, cx).await?;
                let _ = notebook.update(cx, |notebook, cx| notebook.reread(id, read, cx));
            }
            Some(Job::Send(outgoing)) => match send(notebook, id, &outgoing, cx).await {
                Ok(revision) => {
                    let _ = notebook.update(cx, |notebook, cx| notebook.took(id, outgoing, revision, cx));
                }
                Err(refused @ Refusal::Daemon(_)) => {
                    let read = read_note(notebook, id, cx).await?;
                    if read.revision == outgoing.revision {
                        return Err(refused);
                    }
                    let _ = notebook.update(cx, |notebook, cx| notebook.reread(id, read, cx));
                }
                Err(other) => return Err(other),
            },
        }
    }
}

async fn send(
    notebook: &WeakEntity<Notebook>,
    id: &str,
    outgoing: &Outgoing,
    cx: &mut AsyncApp,
) -> Result<u64, Refusal> {
    let id = || id.to_owned();
    if let Some(title) = &outgoing.title {
        let command = Command::TitleNote { id: id(), title: title.clone() };
        notebook.update(cx, |_, cx| Daemon::call::<()>(command, cx)).map_err(|_| Refusal::NotConnected)?.await?;
    }
    let mut revision = outgoing.revision;
    for change in &outgoing.changes {
        let edit = NoteEdit {
            id: id(),
            revision: outgoing.revision,
            start: offset(change.start),
            end: offset(change.end),
            insert: change.insert.clone(),
            piece: change.piece,
            apart: outgoing.apart,
        };
        let edited = notebook
            .update(cx, |_, cx| Daemon::call::<EditedNote>(Command::EditNote(edit), cx))
            .map_err(|_| Refusal::NotConnected)?
            .await?;
        revision = edited.revision;
    }
    if let Some(cursor) = outgoing.cursor {
        notebook
            .update(cx, |_, cx| Daemon::call::<()>(Command::NoteCursor { id: id(), at: offset(cursor) }, cx))
            .map_err(|_| Refusal::NotConnected)?
            .await?;
    }
    Ok(revision)
}

async fn read_note(notebook: &WeakEntity<Notebook>, id: &str, cx: &mut AsyncApp) -> Result<NoteText, Refusal> {
    let command = Command::ReadNote { id: id.to_owned() };
    notebook.update(cx, |_, cx| Daemon::call::<NoteText>(command, cx)).map_err(|_| Refusal::NotConnected)?.await
}

fn offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}
