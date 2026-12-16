use crate::Daemon;
use nova_hub::ClientId;
use nova_notes::{NotesConfig, Sources};
use nova_notes_api::Command;
use nova_socket::{Answer, Caller, done, value};
use std::sync::Arc;

use nova_notes::FEATURE_ID;

pub struct Notes(Arc<nova_notes::Notes>);

impl std::ops::Deref for Notes {
    type Target = nova_notes::Notes;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub fn answer(daemon: &Daemon, _: &Caller, command: &Command) -> Answer {
    let notes = match daemon.module::<Notes>() {
        Ok(notes) => notes,
        Err(e) => return Answer::Now(done(Err(e))),
    };
    let command = command.clone();
    Answer::later(move || match command {
        Command::CreateNote => value(notes.create()),
        Command::OpenNote { id } => done(notes.open(&id)),
        Command::CloseNote { id } => done(notes.close(&id)),
        Command::ReadNote { id } => value(notes.read(&id)),
        Command::EditNote(edit) => value(notes.edit(&edit)),
        Command::TitleNote { id, title } => done(notes.title(&id, &title)),
        Command::PinNote { id, pinned } => done(notes.pin(&id, pinned)),
        Command::ColorNote { id, color } => done(notes.color(&id, color)),
        Command::NoteCursor { id, at } => done(notes.cursor(&id, at)),
        Command::SaveNote { id } => done(notes.save(&id)),
        Command::DeleteNote { id } => done(notes.delete(&id)),
        Command::UndoDeleteNote => done(notes.undo_delete()),
        Command::TrashDeletedNote => done(notes.trash_deleted()),
        Command::SearchNotes { query } => value(notes.search(&query)),
    })
}

impl nova_modules::Module for Notes {
    type App = crate::modules::Novad;
    const ID: &'static str = FEATURE_ID;
    const TOPIC: Option<nova_carrier::Topic> = Some(nova_notes_api::TOPIC);
    type Sources = Sources;
    type Config = NotesConfig;

    fn sources(env: &crate::modules::Env) -> Sources {
        let data_home =
            env.args.data_home.clone().or_else(nova_paths::data_home).unwrap_or_else(|| env.args.state_dir.clone());
        Sources::new(&env.args.state_dir, &data_home, env.home.clone())
    }

    fn config(config: &crate::config::Config) -> NotesConfig {
        config.notes.clone()
    }

    fn start(
        ctx: &crate::modules::Context,
        sources: &Sources,
        config: &NotesConfig,
        _: &[nova_daemon_info::FeatureState],
    ) -> Arc<Self> {
        let (hub, logger) = (Arc::clone(&ctx.hub), Arc::clone(&ctx.logger));
        Arc::new(Self(nova_notes::Notes::start(sources.clone(), config.folder(), hub, logger)))
    }

    fn send_state(&self, client: ClientId) {
        self.0.send_state(client);
    }

    fn stop(&self) {
        self.0.stop();
    }
}
