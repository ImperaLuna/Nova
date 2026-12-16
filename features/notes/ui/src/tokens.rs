use gpui::{Pixels, px};
use std::time::Duration;

macro_rules! tokens {
    ($( $(#[$doc:meta])* $name:ident: $kind:ident = $value:literal; )*) => {
        $( $(#[$doc])* pub const $name: tokens!(@type $kind) = tokens!(@value $kind $value); )*
    };
    (@type px) => { Pixels };
    (@type ratio) => { f32 };
    (@type ms) => { Duration };
    (@value px $value:literal) => { px($value) };
    (@value ratio $value:literal) => { $value };
    (@value ms $value:literal) => { Duration::from_millis($value) };
}

tokens! {
    WIDTH: px = 368.0;
    HEAD_HEIGHT: px = 36.0;
    SEARCH_HEIGHT: px = 34.0;
    TAB_HEIGHT: px = 30.0;
    TAB_WIDTH_MAX: px = 148.0;
    TAB_GAP: px = 2.0;
    TAB_PAD_END: px = 4.0;
    TAB_CLOSE: px = 22.0;
    TAB_CLOSE_ICON: px = 12.0;
    GROUP_HEIGHT: px = 24.0;
    GROUP_PAD: px = 4.0;
    CARD_GAP: px = 8.0;
    CARD_LINE_GAP: px = 6.0;
    CARD_NAME_HEIGHT: px = 16.0;
    SNIPPET_LINE: px = 18.0;
    CARD_STATE_HEIGHT: px = 13.0;
    DOT: px = 8.0;
    DOT_PICKED: px = 12.0;
    SWATCH_WIDTH: px = 16.0;
    TITLE_HEIGHT: px = 46.0;
    TEXT_PAD: px = 14.0;
    FOOT_HEIGHT: px = 40.0;
    SAVE_HEIGHT: px = 26.0;
    BANNER_HEIGHT: px = 46.0;
    BANNER_TINT: ratio = 0.22;
    BLANK_ICON: px = 24.0;
    SOFT_SAVE_PAUSE: ms = 300;
    SOFT_SAVE_AT_LEAST: ms = 2000;
    RETRY_FIRST: ms = 1000;
    RETRY_MOST: ms = 16000;
}

pub const NOTE_SWATCHES: [usize; nova_notes_api::NOTE_COLORS as usize] = [0, 1, 2, 3, 4, 6];
