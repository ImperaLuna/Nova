use super::*;
use nova_base::backoff::{Backoff, wait_out};

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(16);
const MAX_RETRIES: usize = 5;

#[derive(Default)]
pub(crate) struct LookReads {
    changes: u64,
    read_at: Option<u64>,
    catching_up: bool,
}

impl LookReads {
    fn behind(&self) -> bool {
        self.read_at != Some(self.changes)
    }

    fn accept(&mut self, asked_at: u64) -> bool {
        let newest = self.read_at.is_none_or(|read_at| asked_at >= read_at);
        if newest {
            self.read_at = Some(asked_at);
        }
        newest
    }
}

impl Shared {
    pub(crate) async fn look_changed(self: &Arc<Self>, connection: &Connection, owner: &str, path: &str) {
        let read_before = self.with_item(owner, path, |item| {
            item.look_reads.changes += 1;
            item.read.is_some()
        });
        if read_before == Some(true) && !self.read_look(connection, owner, path).await {
            self.catch_up(connection, owner, path);
        }
    }

    pub(crate) async fn first_look(self: &Arc<Self>, connection: &Connection, owner: &str, path: &str, answered: bool) {
        let behind = self.with_item(owner, path, |item| item.look_reads.behind()) == Some(true);
        if behind && !(answered && self.read_look(connection, owner, path).await) {
            self.catch_up(connection, owner, path);
        }
    }

    pub(crate) fn look_changes(&self, owner: &str, path: &str) -> u64 {
        self.with_item(owner, path, |item| item.look_reads.changes).unwrap_or_default()
    }

    pub(crate) fn show_look(&self, item: &mut Item, answer: &LookAnswer, asked_at: u64) {
        if matches!(answer, LookAnswer::Silent) || !item.look_reads.accept(asked_at) {
            return;
        }
        if let (LookAnswer::Props(props), Some(read)) = (answer, item.read.as_mut()) {
            read.look = self.pictures().look(props, item.serial, read.look.written.as_deref());
        }
    }

    async fn read_look(&self, connection: &Connection, owner: &str, path: &str) -> bool {
        let asked_at = self.look_changes(owner, path);
        let answer = item_look(connection, owner, path).await;
        let mut state = lock(&self.state);
        if let Some(item) = state.item_at(owner, path) {
            self.show_look(item, &answer, asked_at);
            self.publish(&mut state);
        }
        !matches!(answer, LookAnswer::Silent)
    }

    fn catch_up(self: &Arc<Self>, connection: &Connection, owner: &str, path: &str) {
        let already = self.with_item(owner, path, |item| std::mem::replace(&mut item.look_reads.catching_up, true));
        if already != Some(false) {
            return;
        }
        let (shared, connection) = (Arc::clone(self), connection.clone());
        let (owner, path) = (owner.to_string(), path.to_string());
        std::thread::spawn(move || {
            let mut backoff = Backoff::new(FIRST_RETRY, LAST_RETRY);
            for _ in 0..MAX_RETRIES {
                wait_out(backoff.next());
                if shared.stopped() {
                    return;
                }
                zbus::block_on(shared.read_look(&connection, &owner, &path));
                if shared.caught_up(&owner, &path) {
                    return;
                }
            }
            shared.with_item(&owner, &path, |item| item.look_reads.catching_up = false);
            let message = format!("{owner}{path} doesn't answer; its icon is read again when it changes");
            shared.logger.info(LOG_SOURCE, &message);
        });
    }

    fn caught_up(&self, owner: &str, path: &str) -> bool {
        self.with_item(owner, path, |item| {
            item.look_reads.catching_up = item.look_reads.behind();
            !item.look_reads.catching_up
        })
        .unwrap_or(true)
    }

    fn with_item<T>(&self, owner: &str, path: &str, with: impl FnOnce(&mut Item) -> T) -> Option<T> {
        lock(&self.state).item_at(owner, path).map(with)
    }
}
