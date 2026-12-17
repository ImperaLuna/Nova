pub fn plain_text(pasted: &str) -> String {
    let mut plain = String::with_capacity(pasted.len());
    let mut characters = pasted.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                characters.next_if_eq(&'\n');
                plain.push('\n');
            }
            '\u{2028}' | '\u{2029}' => plain.push('\n'),
            '\u{a0}' | '\u{2007}' | '\u{202f}' => plain.push(' '),
            '\u{200b}' | '\u{2060}' | '\u{feff}' | '\u{ad}' => {}
            '\n' | '\t' => plain.push(character),
            _ if character.is_control() => {}
            _ => plain.push(character),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_ending_becomes_a_line_break() {
        assert_eq!(plain_text("a\r\nb\rc\u{2028}d\u{2029}e\nf"), "a\nb\nc\nd\ne\nf");
    }

    #[test]
    fn odd_spaces_become_spaces_and_invisible_ones_go() {
        assert_eq!(plain_text("a\u{a0}b\u{202f}c\u{2007}d"), "a b c d");
        assert_eq!(plain_text("sh\u{ad}y\u{200b}ly\u{feff}\u{2060}\u{7}"), "shyly");
    }

    #[test]
    fn tabs_emoji_joiners_and_accents_stay() {
        let kept = "\tcode\u{1F468}\u{200D}\u{1F469}e\u{301}";
        assert_eq!(plain_text(kept), kept);
    }
}
