use gpui::Context;
use nova_screen_copy::Power;
use std::collections::HashSet;

#[derive(Debug, Default)]
pub(crate) struct Sleeping {
    off: HashSet<String>,
}

impl Sleeping {
    pub fn hear(&mut self, change: Power, cx: &mut Context<Self>) {
        if self.follow(change) {
            cx.notify();
        }
    }

    fn follow(&mut self, Power { output, on }: Power) -> bool {
        if on { self.off.remove(&output) } else { self.off.insert(output) }
    }

    pub fn is_off(&self, output: &str) -> bool {
        self.off.contains(output)
    }
}

#[derive(Debug, Default)]
pub(crate) struct Waking {
    was_off: bool,
}

impl Waking {
    pub fn woke(&mut self, off: bool) -> bool {
        std::mem::replace(&mut self.was_off, off) && !off
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn power(output: &str, on: bool) -> Power {
        Power { output: output.into(), on }
    }

    #[test]
    fn a_screen_is_on_until_the_compositor_says_it_is_off() {
        let mut sleeping = Sleeping::default();
        assert!(!sleeping.is_off("DP-1"));
        assert!(!sleeping.follow(power("DP-1", true)), "on already");
        assert!(sleeping.follow(power("DP-1", false)));
        assert!(!sleeping.follow(power("DP-1", false)));
        assert!(sleeping.is_off("DP-1") && !sleeping.is_off("DP-2"));
        assert!(sleeping.follow(power("DP-1", true)));
        assert!(!sleeping.is_off("DP-1"));
    }

    #[test]
    fn a_window_that_first_finds_its_screen_off_still_notices_it_wake_and_only_once() {
        let mut waking = Waking::default();
        assert!(!waking.woke(false), "it was on all along");
        assert!(!waking.woke(true));
        assert!(waking.woke(false));
        assert!(!waking.woke(false));
    }
}
