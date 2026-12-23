use crate::tokens::{COPY_DELAY, COPY_RETRY_FIRST, COPY_RETRY_MOST, COPY_SETTLE, COPY_SPACING};
use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct CopyPlan {
    unseen_since: Option<Instant>,
    settles_at: Option<Instant>,
    copied_at: Option<Instant>,
    failed: Option<Failed>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Failed {
    at: Instant,
    wait: Duration,
}

impl CopyPlan {
    pub fn changed(&mut self, now: Instant) {
        self.unseen_since.get_or_insert(now);
        self.settles_at = Some(now + COPY_SETTLE);
    }

    pub fn due(&self) -> Option<Instant> {
        let wanted = self.unseen_since.map(|since| since + COPY_DELAY).or(self.settles_at)?;
        let spaced = self.copied_at.map(|copied| copied + COPY_SPACING);
        let waited = self.failed.as_ref().map(|failed| failed.at + failed.wait);
        [spaced, waited].into_iter().flatten().chain([wanted]).max()
    }

    pub fn copied(&mut self, at: Instant) {
        self.copied_at = Some(at);
        self.unseen_since = None;
        self.settles_at = self.settles_at.filter(|settles| *settles > at);
    }

    pub fn failed(&mut self, now: Instant) -> bool {
        let wait = self.failed.as_ref().map_or(COPY_RETRY_FIRST, |before| (before.wait * 2).min(COPY_RETRY_MOST));
        self.failed.replace(Failed { at: now, wait }).is_none()
    }

    pub fn worked(&mut self) {
        self.failed = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn run(plan: &mut CopyPlan, until: Instant) -> Vec<Instant> {
        let mut copies = Vec::new();
        while let Some(due) = plan.due().filter(|due| *due <= until) {
            plan.copied(due);
            copies.push(due);
        }
        copies
    }

    #[test]
    fn a_change_is_copied_soon_and_once_more_when_windows_have_settled_then_never() {
        let start = Instant::now();
        let mut plan = CopyPlan::default();
        assert_eq!(plan.due(), None);
        plan.changed(start);
        assert_eq!(run(&mut plan, start + Duration::from_secs(3600)), [start + COPY_DELAY, start + COPY_SETTLE]);
        assert_eq!(plan.due(), None);
    }

    #[test]
    fn a_title_that_never_stops_changing_is_copied_at_the_spacing() {
        let start = Instant::now();
        let mut plan = CopyPlan::default();
        let mut copies = Vec::new();
        for tick in 0..100 {
            let now = start + Duration::from_millis(100) * tick;
            copies.extend(run(&mut plan, now));
            plan.changed(now);
        }
        assert!(copies.windows(2).all(|pair| pair[1] - pair[0] >= COPY_SPACING), "{copies:?}");
        assert!(copies.len() >= 12, "and still kept up with: {}", copies.len());
    }

    #[test]
    fn a_copy_that_was_held_back_is_still_due() {
        let start = Instant::now();
        let mut plan = CopyPlan::default();
        plan.changed(start);
        let later = start + Duration::from_secs(60);
        assert!(plan.due().is_some_and(|due| due < later));
        plan.copied(later);
        assert_eq!(plan.due(), None, "the wait was longer than windows take to settle");
    }

    #[test]
    fn failed_copies_wait_longer_each_time_whatever_the_windows_do() {
        let start = Instant::now();
        let mut plan = CopyPlan::default();
        let mut tries = Vec::new();
        for tick in 0..2000 {
            let now = start + Duration::from_millis(100) * tick;
            plan.changed(now);
            if plan.due().is_some_and(|due| due <= now) {
                assert_eq!(plan.failed(now), tries.is_empty(), "only the first is news");
                tries.push(now);
            }
        }
        let waits: Vec<u64> = tries.windows(2).map(|pair| (pair[1] - pair[0]).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30, 30, 30]);
    }

    #[test]
    fn a_failed_copy_is_tried_again_with_no_new_change_until_one_works() {
        let start = Instant::now();
        let mut plan = CopyPlan::default();
        plan.changed(start);
        let first = start + COPY_DELAY;
        plan.failed(first);
        let second = first + COPY_RETRY_FIRST;
        assert_eq!(plan.due(), Some(second));
        plan.failed(second);
        let third = second + COPY_RETRY_FIRST * 2;
        assert_eq!(plan.due(), Some(third));
        plan.worked();
        plan.copied(third);
        assert_eq!(plan.due(), None);
        plan.changed(third);
        assert_eq!(plan.due(), Some(third + COPY_SPACING), "back to normal");
        assert!(plan.failed(third), "and the next failure is news");
    }
}
