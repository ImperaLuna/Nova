use nova_base::state_file;
use nova_log::Logger;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Session {
    #[serde(default)]
    pub open: Vec<String>,
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub cursors: BTreeMap<String, u32>,
}

impl Session {
    pub fn read(path: &Path, known: impl Fn(&str) -> bool, logger: &Logger) -> Self {
        let mut session: Self = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
                logger.warn(crate::LOG_SOURCE, &format!("ignoring {}: {e}", path.display()));
                Self::default()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => {
                logger.warn(crate::LOG_SOURCE, &format!("can't read {}: {e}", path.display()));
                Self::default()
            }
        };
        let mut seen = std::collections::BTreeSet::new();
        session.open.retain(|id| known(id) && seen.insert(id.clone()));
        session.current = session.current.filter(|id| session.open.contains(id));
        session.cursors.retain(|id, _| known(id));
        session
    }

    pub fn write(&self, path: &Path, logger: &Logger) {
        if let Err(e) = state_file::save(path, self) {
            logger.warn(crate::LOG_SOURCE, &format!("can't save {}: {e}", path.display()));
        }
    }

    pub fn show(&mut self, id: &str) {
        if !self.open.iter().any(|open| open == id) {
            self.open.push(id.to_owned());
        }
        self.current = Some(id.to_owned());
    }

    pub fn close(&mut self, id: &str) {
        self.open.retain(|open| open != id);
        if self.current.as_deref() == Some(id) {
            self.current = None;
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.close(id);
        self.cursors.remove(id);
    }
}
