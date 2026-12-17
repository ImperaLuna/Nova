use md5::{Digest, Md5};
use nova_notes_api::NoteSummary;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const NAME_MAX_CHARS: usize = 120;
const EXCERPT_LINES: usize = 3;
const EXCERPT_MAX_CHARS: usize = 120;

pub(crate) type Fingerprint = [u8; 16];

pub(crate) fn fingerprint(text: &str) -> Fingerprint {
    Md5::digest(text.as_bytes()).into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Note {
    pub id: String,
    pub title: String,
    pub text: String,
    pub pinned: bool,
    pub color: u8,
    pub revision: u64,
    pub changed: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<SavedAs>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SavedAs {
    pub folder: PathBuf,
    pub name: String,
    pub stem: String,
    pub holds: Fingerprint,
    pub apart: bool,
}

impl Note {
    pub fn name(&self) -> String {
        let title = self.title.trim();
        let name = if title.is_empty() { self.first_line().unwrap_or_default() } else { title };
        name.chars().map(|c| if c.is_control() { ' ' } else { c }).take(NAME_MAX_CHARS).collect()
    }

    pub fn is_blank(&self) -> bool {
        self.file.is_none() && self.title.trim().is_empty() && self.text.trim().is_empty()
    }

    fn first_line(&self) -> Option<&str> {
        self.text.lines().map(str::trim).find(|line| !line.is_empty())
    }

    fn excerpt(&self) -> Vec<String> {
        let named_by_text = usize::from(self.title.trim().is_empty());
        self.text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .skip(named_by_text)
            .take(EXCERPT_LINES)
            .map(|line| line.chars().map(|c| if c.is_control() { ' ' } else { c }).take(EXCERPT_MAX_CHARS).collect())
            .collect()
    }

    fn is_saved(&self) -> bool {
        self.file.as_ref().is_some_and(|file| {
            !file.apart && file.stem == crate::files::stem(self) && file.holds == fingerprint(&self.text)
        })
    }

    pub fn summary(&self) -> NoteSummary {
        NoteSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            name: self.name(),
            excerpt: self.excerpt(),
            pinned: self.pinned,
            color: self.color,
            changed: self.changed,
            revision: self.revision,
            saved: self.is_saved(),
            file: self.file.as_ref().map(|file| file.name.clone()),
        }
    }
}

pub(crate) struct Kept {
    pub note: Note,
    pub summary: NoteSummary,
}

impl From<Note> for Kept {
    fn from(note: Note) -> Self {
        Self { summary: note.summary(), note }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, text: &str) -> Note {
        Note {
            id: "1".into(),
            title: title.into(),
            text: text.into(),
            pinned: false,
            color: 0,
            revision: 0,
            changed: 0,
            file: None,
        }
    }

    #[test]
    fn a_title_names_a_note_and_its_first_line_otherwise() {
        let titled = note(" Today ", "one\n\ntwo\nthree\nfour");
        assert_eq!(
            (titled.name(), titled.excerpt()),
            ("Today".into(), vec!["one".into(), "two".into(), "three".into()])
        );
        let untitled = note("", "\n  first\nsecond");
        assert_eq!((untitled.name(), untitled.excerpt()), ("first".into(), vec!["second".to_string()]));
        assert_eq!(note("", " \n").name(), "");
        assert_eq!(note("", "a\tb").name(), "a b", "a name is one plain line");
    }
}
