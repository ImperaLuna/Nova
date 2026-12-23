use crate::tokens::{REOPEN_FIRST, REOPEN_MAX};
use gpui::{SharedString, Task};
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Reopen {
    wait: Duration,
    due: Option<Instant>,
    told: HashSet<SharedString>,
    waking: Option<Task<()>>,
}

impl Reopen {
    pub fn is_news(&mut self, window: SharedString, now: Instant) -> bool {
        if self.due.is_none_or(|due| now > due + REOPEN_MAX) {
            self.told.clear();
            self.wait = Duration::ZERO;
        }
        self.told.insert(window)
    }

    pub fn next_try(&mut self, now: Instant) -> Option<Duration> {
        if self.due.is_some_and(|due| now < due) {
            return None;
        }
        self.wait = (self.wait * 2).clamp(REOPEN_FIRST, REOPEN_MAX);
        self.due = Some(now + self.wait);
        Some(self.wait)
    }

    pub fn wake_with(&mut self, waking: Task<()>) {
        self.waking = Some(waking);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_that_fail_together_share_one_wait_that_doubles() {
        let mut reopen = Reopen::default();
        let mut now = Instant::now();
        let mut waits = Vec::new();
        for _ in 0..5 {
            for window in ["stage", "lock screen"] {
                reopen.is_news(window.into(), now);
            }
            let wait = reopen.next_try(now).unwrap();
            assert_eq!(reopen.next_try(now), None, "the second window waits with the first");
            waits.push(wait);
            now += wait;
        }
        assert_eq!(waits, [REOPEN_FIRST, REOPEN_FIRST * 2, REOPEN_FIRST * 4, REOPEN_MAX, REOPEN_MAX]);
    }

    #[test]
    fn a_window_is_news_once_until_all_has_been_well_for_a_while() {
        let mut reopen = Reopen::default();
        let start = Instant::now();
        assert!(reopen.is_news("stage".into(), start));
        let wait = reopen.next_try(start).unwrap();
        assert!(!reopen.is_news("stage".into(), start + wait));
        assert!(reopen.is_news("lock screen".into(), start + wait));

        let later = start + wait + REOPEN_MAX * 2;
        assert!(reopen.is_news("stage".into(), later));
        assert_eq!(reopen.next_try(later), Some(REOPEN_FIRST));
    }
}
