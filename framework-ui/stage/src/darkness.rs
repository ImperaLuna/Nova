use gpui::{App, Pixels, RenderImage, Size, Window};
use nova_look::motion::Eased;
use nova_look::tokens::DURATION_GLASS;
use nova_look::{Backdrop, Theme, Tint, darkness_picture};
use nova_screen_copy::{COLUMNS, ROWS, SmallCopy};
use std::sync::Arc;
use std::time::Instant;

pub(crate) struct Sight {
    pub copy: SmallCopy,
    pub bar_rows: usize,
}

pub(crate) struct Darkness {
    seen: Option<Sight>,
    tint: Option<Tint>,
    before: Vec<u8>,
    after: Vec<u8>,
    bar_rows: usize,
    turned: Eased,
    picture: Option<Arc<RenderImage>>,
    dropped: Vec<Arc<RenderImage>>,
}

impl Darkness {
    pub fn new(now: Instant) -> Self {
        Self {
            seen: None,
            tint: None,
            before: Vec::new(),
            after: Vec::new(),
            bar_rows: 0,
            turned: Eased::lasting(1.0, DURATION_GLASS, now),
            picture: None,
            dropped: Vec::new(),
        }
    }

    pub fn see(&mut self, sight: Sight, tint: Tint, now: Instant) -> bool {
        let after = needed(&sight, tint);
        self.tint = Some(tint);
        self.bar_rows = sight.bar_rows;
        self.seen = Some(sight);
        self.turn_to(after, now)
    }

    pub fn rest(&mut self, now: Instant) -> bool {
        self.seen.take().is_some() && self.turn_to(vec![Tint::resting(); self.after.len()], now)
    }

    pub fn seen(&self) -> Option<&SmallCopy> {
        self.seen.as_ref().map(|sight| &sight.copy)
    }

    fn turn_to(&mut self, after: Vec<u8>, now: Instant) -> bool {
        if after == self.after {
            return false;
        }
        self.before = if self.after.is_empty() { vec![Tint::resting(); after.len()] } else { self.shown(now) };
        self.after = after;
        self.turned.jump_to(0.0, now);
        self.turned.set_target(1.0, now);
        self.draw();
        true
    }

    fn shown(&self, now: Instant) -> Vec<u8> {
        let turned = self.turned.value(now);
        let between = |(before, after): (&u8, &u8)| {
            let (before, after) = (f32::from(*before), f32::from(*after));
            (before + (after - before) * turned).round() as u8
        };
        self.before.iter().zip(&self.after).map(between).collect()
    }

    fn draw(&mut self) {
        let picture = darkness_picture(&self.before, &self.after, COLUMNS as u32);
        self.dropped.extend(std::mem::replace(&mut self.picture, picture));
    }

    pub fn turning(&self, now: Instant) -> bool {
        !self.turned.settled(now)
    }

    pub fn behind(
        &mut self,
        screen: Size<Pixels>,
        now: Instant,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Backdrop> {
        self.follow_theme(Tint::of(Theme::of(cx)));
        for picture in self.dropped.drain(..) {
            cx.drop_image(picture, Some(window));
        }
        self.picture.clone().map(|picture| Backdrop::new(picture, self.turned.value(now), screen, self.bar_rows))
    }

    fn follow_theme(&mut self, tint: Tint) {
        if self.tint == Some(tint) {
            return;
        }
        if let Some(seen) = &self.seen {
            self.after = needed(seen, tint);
            self.before.clone_from(&self.after);
            self.tint = Some(tint);
            self.draw();
        }
    }
}

fn needed(sight: &Sight, tint: Tint) -> Vec<u8> {
    let own: Vec<u8> = sight.copy.pixels().iter().map(|pixel| tint.over(*pixel)).collect();
    let darkest_near = |spot: usize| {
        let (row, column) = (spot / COLUMNS, spot % COLUMNS);
        let rows = if row < sight.bar_rows {
            row..=row
        } else {
            row.saturating_sub(1).max(sight.bar_rows)..=(row + 1).min(ROWS - 1)
        };
        let columns = column.saturating_sub(1)..=(column + 1).min(COLUMNS - 1);
        rows.flat_map(|row| columns.clone().map(move |column| row * COLUMNS + column))
            .filter_map(|near| own.get(near))
            .fold(0, |darkest, near| darkest.max(*near))
    };
    (0..own.len()).map(darkest_near).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{black, white};

    const WHITE: [u8; 3] = [255; 3];
    const DARK: [u8; 3] = [20; 3];

    fn sight(pixel: impl Fn(usize, usize) -> [u8; 3]) -> Sight {
        Sight { copy: SmallCopy::filled(pixel), bar_rows: 1 }
    }

    fn half_white() -> Sight {
        sight(|column, _| if column < COLUMNS / 2 { WHITE } else { DARK })
    }

    #[test]
    fn glass_stays_as_dark_as_a_bright_window_needs_up_to_its_edge_and_a_spot_past_it() {
        let (white, dark) = (smoked().over(WHITE), smoked().over(DARK));
        let page = |column, row| if (10..20).contains(&column) && (5..9).contains(&row) { WHITE } else { DARK };
        let needed = needed(&sight(page), smoked());
        let at = |column: usize, row: usize| needed[row * COLUMNS + column];
        assert_eq!(
            [at(8, 6), at(9, 6), at(10, 6), at(19, 6), at(20, 6), at(21, 6)],
            [dark, white, white, white, white, dark]
        );
        assert_eq!([at(15, 3), at(15, 4), at(15, 8), at(15, 9), at(15, 10)], [dark, white, white, white, dark]);
    }

    #[test]
    fn the_bar_goes_by_the_wallpaper_it_is_over_not_the_window_below() {
        let needed = needed(&sight(|_, row| if row == 0 { DARK } else { WHITE }), smoked());
        assert!(needed[..COLUMNS].iter().all(|spot| *spot == smoked().over(DARK)));
        assert!(needed[COLUMNS..].iter().all(|spot| *spot == smoked().over(WHITE)));
    }

    fn smoked() -> Tint {
        Tint::new(black(), white())
    }

    #[test]
    fn the_first_copy_turns_from_the_resting_glass_and_only_the_white_half_darkens() {
        let now = Instant::now();
        let mut darkness = Darkness::new(now);
        assert!(darkness.see(half_white(), smoked(), now));
        assert!(darkness.shown(now).iter().all(|spot| *spot == Tint::resting()));
        assert!(darkness.turning(now));
        let later = now + DURATION_GLASS;
        assert!(!darkness.turning(later));
        let shown = darkness.shown(later);
        assert!(shown[0] > Tint::resting());
        assert!(shown[COLUMNS - 1] < Tint::resting());
    }

    #[test]
    fn a_copy_that_looks_the_same_draws_nothing() {
        let now = Instant::now();
        let mut darkness = Darkness::new(now);
        darkness.see(half_white(), smoked(), now);
        let later = now + DURATION_GLASS;
        assert!(!darkness.see(half_white(), smoked(), later));
        assert!(!darkness.turning(later));
        assert!(darkness.dropped.is_empty());
    }

    #[test]
    fn a_copy_that_comes_while_it_turns_goes_on_from_what_is_shown() {
        let now = Instant::now();
        let mut darkness = Darkness::new(now);
        darkness.see(half_white(), smoked(), now);
        let halfway = now + DURATION_GLASS / 2;
        let shown = darkness.shown(halfway);
        assert!(darkness.see(sight(|_, _| DARK), smoked(), halfway));
        assert_eq!(darkness.shown(halfway), shown);
    }

    #[test]
    fn with_nothing_known_behind_it_goes_back_to_rest_once() {
        let now = Instant::now();
        let mut darkness = Darkness::new(now);
        assert!(!darkness.rest(now), "it never left");
        darkness.see(half_white(), smoked(), now);
        assert!(darkness.rest(now));
        assert!(!darkness.rest(now));
        assert!(darkness.shown(now + DURATION_GLASS).iter().all(|spot| *spot == Tint::resting()));
    }

    #[test]
    fn a_new_theme_works_the_same_copy_out_again_at_once() {
        let now = Instant::now();
        let mut darkness = Darkness::new(now);
        darkness.see(half_white(), smoked(), now);
        let later = now + DURATION_GLASS;
        darkness.follow_theme(Tint::new(white(), black()));
        let shown = darkness.shown(later);
        assert!(shown[0] < shown[COLUMNS - 1], "dark ink needs the light glass over the dark half");
    }
}
