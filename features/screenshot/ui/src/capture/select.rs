use super::Capture;
use crate::pick::{ScreenFrame, saved, size_label, to_layout};
use crate::selection::{Kind, Picked, Selection, on_layout};
use crate::toolbar::Ask;
use gpui::{App, Bounds, Context, Pixels, Point, bounds, point, px};
use nova_screenshot_api::{CaptureMode, CaptureRegion};
use nova_stage::{Screen, Stage};

impl Capture {
    pub(super) fn select(&self, cx: &mut Context<Self>, change: impl FnOnce(&mut Selection)) {
        self.selection.update(cx, |selection, cx| {
            let before = selection.clone();
            change(selection);
            if *selection != before {
                cx.notify();
            }
        });
    }

    pub(super) fn reset_selection(&self, cx: &mut Context<Self>) {
        self.select(cx, |selection| *selection = Selection::default());
    }

    pub fn kind(&self) -> Kind {
        if self.record.picking { Kind::Video } else { Kind::Shot }
    }

    pub fn takes_picks(&self, cx: &App) -> bool {
        let showing = self.record.picking || (self.frames.is_some() && !self.record.held && !self.saving);
        showing && !self.counting() && !self.selection.read(cx).is_recorded()
    }

    pub fn press(&self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.takes_picks(cx) {
            let screens = screens(cx);
            self.select(cx, |selection| selection.press(at, self.mode, &screens));
        }
    }

    pub fn follow_pointer(&self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let screens = screens(cx);
        self.select(cx, |selection| selection.follow(at, self.kind(), &screens));
    }

    pub fn release(&mut self, cx: &mut Context<Self>) {
        let screens = screens(cx);
        let mut picked = None;
        self.select(cx, |selection| picked = selection.release(self.mode, self.kind(), &screens));
        match picked {
            Some(Picked::Screen(screen)) if self.kind() == Kind::Video => {
                self.start_recording(&screen, on_layout(&screen), cx);
            }
            Some(Picked::Screen(screen)) => self.save(on_layout(&screen), cx),
            Some(Picked::Region(region)) => self.save(region, cx),
            None => {}
        }
    }

    pub fn asked(&mut self, ask: Ask, cx: &mut Context<Self>) {
        self.select(cx, Selection::let_go);
        match ask {
            Ask::Mode(_) | Ask::DesktopAudio | Ask::MicAudio if self.counting() => {}
            Ask::Mode(mode) => self.set_mode(mode, cx),
            Ask::Video(video) => self.switch_kind(video, cx),
            Ask::DesktopAudio => self.toggle_desktop_audio(cx),
            Ask::MicAudio => self.toggle_mic_audio(cx),
            Ask::Close => self.cancel(cx),
        }
    }

    pub fn record_selection(&mut self, cx: &mut Context<Self>) {
        let ready = self.selection.read(cx).ready().map(|(screen, region)| (screen.clone(), region));
        if let Some((screen, region)) = ready.filter(|_| self.kind() == Kind::Video && !self.counting()) {
            self.start_recording(&screen, region, cx);
        }
    }

    fn start_recording(&mut self, screen: &Screen, area: Bounds<Pixels>, cx: &mut Context<Self>) {
        self.select(cx, |selection| selection.record(screen.id, area));
        let on_screen = bounds(area.origin - screen.origin, area.size);
        let region = (self.mode == CaptureMode::Region).then(|| to_layout(on_screen, screen.origin));
        self.record(screen.name.to_string(), region, cx);
    }

    pub(super) fn saved_region(&self, region: Bounds<Pixels>, cx: &App) -> Option<CaptureRegion> {
        let screens = screens(cx);
        let frames: Vec<ScreenFrame> = self
            .frames
            .iter()
            .flatten()
            .filter_map(|frame| {
                let screen = screens.iter().find(|screen| screen.name.as_ref() == frame.output)?;
                Some(ScreenFrame { output: frame.output.clone(), on_layout: on_layout(screen), pixels: frame.pixels })
            })
            .collect();
        saved(region, &frames)
    }

    pub fn label(&self, region: Bounds<Pixels>, cx: &App) -> String {
        match self.kind() {
            Kind::Shot => {
                self.saved_region(region, cx).map_or_else(String::new, |region| size_label(region.width, region.height))
            }
            Kind::Video => {
                let layout = to_layout(region, point(px(0.0), px(0.0)));
                size_label(layout.width, layout.height)
            }
        }
    }
}

fn screens(cx: &App) -> Vec<Screen> {
    Stage::screens(cx).map(|screens| screens.read(cx).list().to_vec()).unwrap_or_default()
}
