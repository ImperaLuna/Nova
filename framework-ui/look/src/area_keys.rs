#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Key {
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
    All,
    Enter,
    Tab,
    Backspace { word: bool },
    Delete { word: bool },
    Sideways { right: bool, selecting: bool, word: bool },
    Vertical { rows: Rows, selecting: bool },
    RowEnd { end: bool, selecting: bool },
    TextEnd { end: bool, selecting: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rows {
    Up,
    Down,
    PageUp,
    PageDown,
}

impl Key {
    pub fn of(key: &str, shift: bool, control: bool) -> Option<Self> {
        let vertical = |rows| Some(Self::Vertical { rows, selecting: shift });
        match key {
            "c" if control => Some(Self::Copy),
            "x" if control => Some(Self::Cut),
            "v" if control => Some(Self::Paste),
            "insert" if shift => Some(Self::Paste),
            "insert" if control => Some(Self::Copy),
            "z" if control && shift => Some(Self::Redo),
            "z" if control => Some(Self::Undo),
            "y" if control => Some(Self::Redo),
            "a" if control => Some(Self::All),
            "enter" if !control => Some(Self::Enter),
            "tab" if !shift && !control => Some(Self::Tab),
            "backspace" => Some(Self::Backspace { word: control }),
            "delete" => Some(Self::Delete { word: control }),
            "left" | "right" => Some(Self::Sideways { right: key == "right", selecting: shift, word: control }),
            "up" => vertical(Rows::Up),
            "down" => vertical(Rows::Down),
            "pageup" => vertical(Rows::PageUp),
            "pagedown" => vertical(Rows::PageDown),
            "home" | "end" if control => Some(Self::TextEnd { end: key == "end", selecting: shift }),
            "home" | "end" => Some(Self::RowEnd { end: key == "end", selecting: shift }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_escape_and_unknown_shortcuts_are_left_to_others() {
        assert_eq!(Key::of("c", false, false), None);
        assert_eq!(Key::of("escape", false, false), None);
        assert_eq!(Key::of("s", false, true), None, "Ctrl+S is the owner's");
        assert_eq!(Key::of("tab", true, false), None);
    }

    #[test]
    fn the_usual_shortcuts_are_the_text_area_s() {
        assert_eq!(Key::of("z", true, true), Some(Key::Redo));
        assert_eq!(Key::of("y", false, true), Some(Key::Redo));
        assert_eq!(Key::of("insert", true, false), Some(Key::Paste));
        assert_eq!(Key::of("v", true, true), Some(Key::Paste), "Ctrl+Shift+V pastes too");
        assert_eq!(Key::of("end", true, true), Some(Key::TextEnd { end: true, selecting: true }));
    }
}
