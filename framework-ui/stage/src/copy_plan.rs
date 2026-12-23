use crate::tokens::{COPY_DELAY, COPY_SETTLE, COPY_SPACING};
use std::time::Instant;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct CopyPlan {
    unseen_since: Option<Instant>,
    settles_at: Option<Instant>,
    copied_at: Option<Instant>,
}

impl CopyPlan {
    pub fn changed(&mut self, now: Instant) {
        self.unseen_since.get_or_insert(now);
        self.settles_at = Some(now + COPY_SETTLE);
    }

    pub fn due(&self) -> Option<Instant> {
        let wanted = self.unseen_since.map(|since| since + COPY_DELAY).or(self.settles_at)?;
        Some(self.copied_at.map_or(wanted, |copied| wanted.max(copied + COPY_SPACING)))
    }

    pub fn copied(&mut self, at: Instant) {
        self.copied_at = Some(at);
        self.unseen_since = None;
        self.settles_at = self.settles_at.filter(|settles| *settles > at);
    }

    pub fn give_up(&mut self) {
        self.unseen_since = None;
        self.settles_at = None;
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
    fn giving_up_waits_for_the_next_change() {
        let start = Instant::now();
        let mut plan = CopyPlan::default();
        plan.changed(start);
        plan.give_up();
        assert_eq!(plan.due(), None);
        plan.changed(start);
        assert!(plan.due().is_some());
    }
}
