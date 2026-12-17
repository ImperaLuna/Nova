use crate::tokens::{
    BANNER_HEIGHT, CARD_GAP, CARD_LINE_GAP, CARD_NAME_HEIGHT, CARD_STATE_HEIGHT, GROUP_HEIGHT, HEAD_HEIGHT,
    SEARCH_HEIGHT, SNIPPET_LINE, TAB_HEIGHT,
};
use nova_look::tokens::{BAR_GAP, PAD, QUICK_SETTINGS_GAP, QUICK_SETTINGS_PAD};
use nova_notes_api::NoteSummary;

const PINNED: &str = "Pinned";
const RECENT: &str = "Recent";

#[derive(Debug, Clone, Copy)]
pub enum Row<'a> {
    Group(&'static str),
    Note(&'a NoteSummary),
}

impl Row<'_> {
    fn height(&self) -> f32 {
        match self {
            Self::Group(_) => f32::from(GROUP_HEIGHT),
            Self::Note(note) => card_height(note.excerpt.len()),
        }
    }
}

pub fn card_height(lines: usize) -> f32 {
    let snippet = SNIPPET_LINE * lines as f32;
    let gaps = CARD_LINE_GAP * if lines == 0 { 1.0 } else { 2.0 };
    f32::from(PAD * 2.0 + CARD_NAME_HEIGHT + snippet + CARD_STATE_HEIGHT + gaps)
}

pub fn rows<'a>(notes: &'a [NoteSummary], found: Option<&[String]>) -> Vec<Row<'a>> {
    if let Some(found) = found {
        return found.iter().filter_map(|id| notes.iter().find(|note| note.id == *id)).map(Row::Note).collect();
    }
    let mut rows = Vec::new();
    for (name, pinned) in [(PINNED, true), (RECENT, false)] {
        let group: Vec<Row> = notes.iter().filter(|note| note.pinned == pinned).map(Row::Note).collect();
        if !group.is_empty() {
            rows.push(Row::Group(name));
            rows.extend(group);
        }
    }
    rows
}

pub struct Layout<'a> {
    pub placed: Vec<(f32, Row<'a>)>,
    height: f32,
}

impl<'a> Layout<'a> {
    pub fn of(rows: Vec<Row<'a>>) -> Self {
        let gap = f32::from(CARD_GAP);
        let mut top = 0.0;
        let placed: Vec<(f32, Row)> = rows
            .into_iter()
            .map(|row| {
                let placed = (top, row);
                top += row.height() + gap;
                placed
            })
            .collect();
        Self { height: (top - gap).max(0.0), placed }
    }

    pub fn furthest(&self, shown: f32) -> f32 {
        (self.height - shown).max(0.0)
    }

    pub fn visible(&self, offset: f32, shown: f32) -> std::ops::Range<usize> {
        let first = self.placed.partition_point(|(top, row)| top + row.height() <= offset);
        let last = self.placed.partition_point(|(top, _)| *top < offset + shown);
        first..last.max(first)
    }
}

pub fn list_room(screen_height: f32, has_tabs: bool, banners: usize) -> f32 {
    let gap = QUICK_SETTINGS_GAP;
    let mut taken = BAR_GAP + QUICK_SETTINGS_PAD + HEAD_HEIGHT + gap + SEARCH_HEIGHT + gap;
    if has_tabs {
        taken += TAB_HEIGHT + gap;
    }
    taken += (BANNER_HEIGHT + gap) * banners as f32;
    (screen_height - f32::from(taken)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, pinned: bool, lines: usize) -> NoteSummary {
        NoteSummary {
            id: id.into(),
            title: String::new(),
            name: id.into(),
            excerpt: vec!["line".into(); lines],
            pinned,
            color: 0,
            changed: 0,
            revision: 0,
            saved: false,
            file: None,
        }
    }

    fn named(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Group(name) => format!("[{name}]"),
                Row::Note(note) => note.id.clone(),
            })
            .collect()
    }

    #[test]
    fn pinned_notes_have_their_own_group_and_an_empty_group_no_heading() {
        let both = [note("a", true, 1), note("b", false, 1)];
        assert_eq!(named(&rows(&both, None)), ["[Pinned]", "a", "[Recent]", "b"]);
        assert_eq!(named(&rows(&both[1..], None)), ["[Recent]", "b"]);
        assert!(rows(&[], None).is_empty());
    }

    #[test]
    fn what_a_search_found_keeps_its_order_without_groups() {
        let notes = [note("a", true, 1), note("b", false, 1)];
        let found = ["b".to_string(), "gone".to_string(), "a".to_string()];
        assert_eq!(named(&rows(&notes, Some(&found))), ["b", "a"]);
    }

    #[test]
    fn only_the_cards_in_view_are_drawn() {
        let notes: Vec<NoteSummary> = (0..100).map(|index| note(&index.to_string(), false, 3)).collect();
        let layout = Layout::of(rows(&notes, None));
        let shown = layout.visible(0.0, 400.0);
        assert_eq!(shown.start, 0);
        assert!(shown.end < 8, "{shown:?}");
        let end = layout.furthest(400.0);
        assert_eq!(layout.visible(end, 400.0).end, layout.placed.len());
        assert_eq!(Layout::of(Vec::new()).furthest(400.0), 0.0);
    }

    #[test]
    fn tabs_and_banners_take_their_room_from_the_list() {
        let plain = list_room(1080.0, false, 0);
        assert!(list_room(1080.0, true, 0) < plain);
        assert!(list_room(1080.0, true, 1) < list_room(1080.0, true, 0));
    }
}
