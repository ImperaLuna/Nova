use crate::copy_plan::CopyPlan;
use crate::covers::Covers;
use crate::darkness::{Darkness, Sight};
use crate::scenes::{Change, Scene, Scenes};
use crate::sleeping::{Sleeping, Waking};
use crate::stage;
use crate::tokens::COPY_DELAY;
use crate::view::StageView;
use gpui::{AnyWindowHandle, App, Bounds, Context, Entity, Pixels, SessionLockState, Size, Task, Window};
use nova_look::tokens::{BAR_GAP, BAR_HEIGHT, SHADOW_BLUR, SHADOW_OFFSET};
use nova_look::{Shape, Theme, Tint};
use nova_screen_copy::{Problem, ROWS, SmallCopy, Spot};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

pub(crate) struct Behind {
    pub darkness: Rc<RefCell<Darkness>>,
    scene: Option<Scene>,
    plan: CopyPlan,
    wake: Option<Task<()>>,
    copying: Option<Task<()>>,
    windows_changed: bool,
    screens_covered: bool,
    partly_hidden: bool,
    unsupported: bool,
    waking: Waking,
    logged: Logged,
}

impl Behind {
    pub fn new(now: Instant) -> Self {
        Self {
            darkness: Rc::new(RefCell::new(Darkness::new(now))),
            scene: None,
            plan: CopyPlan::default(),
            wake: None,
            copying: None,
            windows_changed: false,
            screens_covered: false,
            partly_hidden: false,
            unsupported: false,
            waking: Waking::default(),
            logged: Logged::Nothing,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Logged {
    Nothing,
    CanTell,
    Waits,
}

struct Asked {
    at: Instant,
    covering: Vec<Spot>,
}

enum Seen {
    Clear,
    Moving,
    Covered,
    Locked,
    Off,
}

impl StageView {
    pub fn follow_scenes(&mut self, scenes: Entity<Scenes>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = scenes.read(cx).of(&self.screen.name) else {
            return;
        };
        let change = match &self.behind.scene {
            Some(before) => scene.change_from(before),
            None => Some(Change::Windows),
        };
        let Some(change) = change else {
            return;
        };
        self.behind.scene = Some(scene.clone());
        self.behind.windows_changed |= change == Change::Windows;
        self.look_behind(window, cx);
    }

    pub fn look_behind_after_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = self.panels.read(cx).open.covers_all_screens();
        if std::mem::replace(&mut self.behind.screens_covered, covered) && !covered {
            self.look_behind(window, cx);
        } else {
            self.plan_copy(window, cx);
        }
    }

    pub fn share_darkness(&self, cx: &mut Context<Self>) {
        let (id, darkness) = (self.screen.id, self.behind.darkness.clone());
        if let Some(shades) = stage::shades(cx) {
            shades.update(cx, |shades, _| shades.add(id, darkness));
        }
    }

    pub fn follow_covers(&mut self, covers: Entity<Covers>, window: &mut Window, cx: &mut Context<Self>) {
        if self.behind.partly_hidden && !covers.read(cx).any(self.screen.id) {
            self.look_behind(window, cx);
        } else {
            self.plan_copy(window, cx);
        }
    }

    fn covering(&self, now: Instant, cx: &mut Context<Self>) -> Vec<Spot> {
        let Some(covers) = stage::covers(cx) else { return Vec::new() };
        let open: Vec<_> = cx.windows().iter().map(AnyWindowHandle::window_id).collect();
        covers.update(cx, |covers, _| covers.forget_closed(&open));
        covers.read(cx).shapes(self.screen.id, now).iter().map(|shape| spot(shape, self.screen.size)).collect()
    }

    fn darkness_changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(shades) = stage::shades(cx) {
            shades.update(cx, |_, cx| cx.notify());
        }
    }

    pub fn look_behind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.behind.plan.changed(Instant::now());
        self.plan_copy(window, cx);
    }

    pub fn plan_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.behind.unsupported || self.behind.copying.is_some() {
            return;
        }
        self.behind.wake = self.behind.plan.due().map(|due| self.wake_at(due, window, cx));
    }

    fn wake_at(&self, at: Instant, window: &mut Window, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn_in(window, async move |stage, cx| {
            cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
            let _ = stage.update_in(cx, StageView::copy_if_clear);
        })
    }

    fn sees(&self, now: Instant, cx: &Context<Self>) -> Seen {
        if self.is_off(cx) {
            Seen::Off
        } else if cx.session_lock_state() != SessionLockState::Unlocked {
            Seen::Locked
        } else if self.panels.read(cx).open.covers(self.screen.id) || self.hidden(now, cx) {
            Seen::Covered
        } else if self.moving(now) || self.panel_items().any(|panel| !panel.closed(now) || panel.cover.get()) {
            Seen::Moving
        } else {
            Seen::Clear
        }
    }

    fn hidden(&self, now: Instant, cx: &App) -> bool {
        stage::covers(cx).is_some_and(|covers| covers.read(cx).hides(self.screen.id, self.screen.size, now))
    }

    fn copy_if_clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        match self.sees(now, cx) {
            Seen::Clear => self.copy(now, window, cx),
            Seen::Moving => self.behind.wake = Some(self.wake_at(now + COPY_DELAY, window, cx)),
            Seen::Covered if self.behind.windows_changed => self.rest(now, cx),
            Seen::Covered => {}
            Seen::Locked => {}
            Seen::Off => self.wait_for_the_screen(),
        }
    }

    fn is_off(&self, cx: &App) -> bool {
        stage::sleeping(cx).is_some_and(|sleeping| sleeping.read(cx).is_off(&self.screen.name))
    }

    pub fn follow_power(&mut self, _: Entity<Sleeping>, window: &mut Window, cx: &mut Context<Self>) {
        let off = self.is_off(cx);
        if self.behind.waking.woke(off) {
            self.look_behind(window, cx);
        }
    }

    fn wait_for_the_screen(&mut self) {
        self.behind.waking.woke(true);
        if std::mem::replace(&mut self.behind.logged, Logged::Waits) != Logged::Waits {
            eprintln!("INFO nova-ui: {} is off, so the glass looks behind it once it is on", self.screen.name);
        }
    }

    fn rest(&mut self, now: Instant, cx: &mut Context<Self>) {
        if self.behind.darkness.borrow_mut().rest(now) {
            self.darkness_changed(cx);
            self.redraw_panel_window(cx);
        }
    }

    fn copy(&mut self, asked: Instant, window: &mut Window, cx: &mut Context<Self>) {
        let Some(copy) = stage::copy_screen(&self.screen.name, cx) else {
            return;
        };
        let covering = self.covering(asked, cx);
        self.behind.copying = Some(cx.spawn_in(window, async move |stage, cx| {
            let copied = copy.await;
            let _ = stage.update_in(cx, |stage, window, cx| {
                stage.behind.copying = None;
                stage.copied(copied, Asked { at: asked, covering }, cx);
                stage.plan_copy(window, cx);
            });
        }));
    }

    fn copied(&mut self, copied: Result<SmallCopy, Problem>, asked: Asked, cx: &mut Context<Self>) {
        let now = Instant::now();
        match copied {
            Ok(mut copy) => {
                self.behind.plan.worked();
                if std::mem::replace(&mut self.behind.logged, Logged::CanTell) != Logged::CanTell {
                    eprintln!("INFO nova-ui: the glass can tell what is behind it on {}", self.screen.name);
                }
                if !matches!(self.sees(now, cx), Seen::Clear) {
                    return;
                }
                if self.frames.is_some() {
                    let took = now.saturating_duration_since(asked.at).as_secs_f64() * 1000.0;
                    eprintln!("INFO nova-ui: copied {} for the glass in {took:.1} ms", self.screen.name);
                }
                let covering = [asked.covering, self.covering(now, cx)].concat();
                self.see_past(&mut copy, &covering);
                self.behind.windows_changed = false;
                self.behind.plan.copied(asked.at);
                let sight = Sight { copy, bar_rows: bar_rows(self.screen.size.height) };
                let changed = self.behind.darkness.borrow_mut().see(sight, Tint::of(Theme::of(cx)), now);
                if changed {
                    self.darkness_changed(cx);
                }
            }
            Err(_) if self.is_off(cx) => {}
            Err(problem) => {
                self.behind.logged = Logged::Nothing;
                self.behind.unsupported = matches!(problem, Problem::Unsupported(_));
                if self.behind.plan.failed(now) {
                    let name = &self.screen.name;
                    eprintln!("WARN nova-ui: the glass can't tell what is behind it on {name}: {problem}");
                }
                self.rest(now, cx);
            }
        }
    }

    fn see_past(&mut self, copy: &mut SmallCopy, covering: &[Spot]) {
        let darkness = self.behind.darkness.borrow();
        match darkness.seen().filter(|_| !self.behind.windows_changed) {
            Some(earlier) => {
                copy.paint_out(&self.own_spots());
                copy.keep(earlier, covering);
            }
            None => copy.paint_out(&[self.own_spots().as_slice(), covering].concat()),
        }
        self.behind.partly_hidden = !covering.is_empty();
    }

    fn own_spots(&self) -> Vec<Spot> {
        let sent = self.sent.borrow();
        let shapes = sent.as_ref().map_or(&[][..], |sent| sent.0.as_slice());
        shapes.iter().map(|shape| spot(shape, self.screen.size)).collect()
    }
}

fn bar_rows(screen_height: Pixels) -> usize {
    ((BAR_GAP + BAR_HEIGHT) / screen_height * ROWS as f32).ceil() as usize
}

fn spot(shape: &Shape, screen: Size<Pixels>) -> Spot {
    let Bounds { origin, size } = shape.bounds;
    Spot {
        left: (origin.x - SHADOW_BLUR) / screen.width,
        top: (origin.y - SHADOW_BLUR) / screen.height,
        right: (origin.x + size.width + SHADOW_BLUR) / screen.width,
        bottom: (origin.y + size.height + SHADOW_OFFSET + SHADOW_BLUR) / screen.height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn the_bar_s_rows_are_the_ones_a_pill_reaches_into() {
        assert_eq!([px(1728.0), px(1440.0), px(1080.0)].map(bar_rows), [1, 1, 2]);
    }

    #[test]
    fn a_pill_s_spot_has_room_for_its_shadow() {
        let bounds = Bounds { origin: point(px(500.0), px(30.0)), size: size(px(200.0), px(30.0)) };
        let spot = spot(&Shape::new(bounds, px(15.0)), size(px(1000.0), px(500.0)));
        assert_eq!(spot, Spot { left: 0.47, top: 0.0, right: 0.73, bottom: 0.2 });
    }
}
