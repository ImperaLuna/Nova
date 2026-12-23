use crate::capture::{Capture, Frame, Picking};
use crate::pick::{around, on_pixels, under_region};
use crate::selection::{OnScreen, Selection};
use crate::tokens::{BADGE_HEIGHT, BUTTON_HEIGHT, BUTTON_PAD, FONT_SIZE_COUNTDOWN, OUTLINE, RECORD_DOT, veil};
use crate::toolbar::{Ask, Layout, Look, toolbar};
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, Render, RenderImage, SharedString, Styled, Subscription, TextRun, WeakEntity, Window,
    WindowHandle, bounds, canvas, div, img,
    layer_shell::{Anchor, KeyboardInteractivity, Layer},
    point, px, size,
};
use nova_look::motion::Eased;
use nova_look::tokens::{
    CHIP_PAD, DURATION_FADE, DURATION_PANEL, FONT_MONO, FONT_SANS, FONT_SIZE, FONT_SIZE_SMALL, GAP, ICON_GAP,
    WEIGHT_LABEL, WEIGHT_TITLE,
};
use nova_look::{LookStyled, Shape, ShellWindow, Theme, set_blur_region};
use nova_screenshot_api::CaptureMode;
use nova_stage::{FrameLog, Screen, Stage};
use std::sync::Arc;
use std::time::Instant;

const NAMESPACE: &str = "nova-capture";
const EDGES: Anchor = Anchor::TOP.union(Anchor::LEFT);
const RESTING: Pixels = px(1.0);

struct Shows {
    frame: Option<Frame>,
    mode: CaptureMode,
    video: bool,
    busy: bool,
    countdown: u32,
    can_switch: bool,
    switched: bool,
    desktop_audio: bool,
    mic_audio: bool,
}

impl From<Picking<'_>> for Shows {
    fn from(picking: Picking<'_>) -> Self {
        Self {
            frame: picking.frame.cloned(),
            mode: picking.mode,
            video: picking.video,
            busy: picking.busy,
            countdown: picking.countdown,
            can_switch: picking.can_switch,
            switched: picking.switched,
            desktop_audio: picking.desktop_audio,
            mic_audio: picking.mic_audio,
        }
    }
}

pub struct PickerWindow {
    screen: Screen,
    capture: WeakEntity<Capture>,
    focus: FocusHandle,
    shown: bool,
    grown: Eased,
    faded: Eased,
    knob: Eased,
    sounds: Eased,
    selected: OnScreen,
    video: bool,
    sent: Option<Bounds<Pixels>>,
    frames: Option<FrameLog>,
    _followed: Vec<Subscription>,
}

impl PickerWindow {
    pub fn open(screen: &Screen, capture: WeakEntity<Capture>, cx: &mut App) -> Option<WindowHandle<Self>> {
        let mut shell = ShellWindow::new(screen.id, size(RESTING, RESTING));
        shell.layer = Layer::Overlay;
        shell.anchor = EDGES;
        shell.namespace = NAMESPACE;
        let screen = screen.clone();
        let frames = Stage::logs_frames(cx)
            .then(|| FrameLog::new(format!("{}/screenshot-picker", screen.name), screen.refresh, Instant::now()));
        let opened = cx.open_window_sync(shell.options(), move |window, cx| {
            window.set_input_region(Some(&[]));
            cx.new(|cx: &mut Context<Self>| {
                let followed = capture.upgrade().map_or_else(Vec::new, |capture| {
                    let selection = capture.read(cx).selection.clone();
                    vec![cx.observe(&capture, |_, _, cx| cx.notify()), cx.observe(&selection, Self::follow_selection)]
                });
                let now = Instant::now();
                Self {
                    screen,
                    capture,
                    focus: cx.focus_handle(),
                    shown: false,
                    grown: Eased::lasting(0.0, DURATION_PANEL, now),
                    faded: Eased::lasting(0.0, DURATION_FADE, now),
                    knob: Eased::lasting(0.0, DURATION_PANEL, now),
                    sounds: Eased::lasting(0.0, DURATION_PANEL, now),
                    selected: OnScreen::default(),
                    video: false,
                    sent: None,
                    frames,
                    _followed: followed,
                }
            })
        });
        match opened {
            Ok(window) => Some(window),
            Err(error) => {
                eprintln!("ERROR nova-ui: can't open the region picker's window: {error:#}");
                None
            }
        }
    }

    pub fn set_screen(&mut self, screen: &Screen, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen != *screen {
            if self.shown && self.screen.size != screen.size {
                window.resize(screen.size);
            }
            self.screen = screen.clone();
            cx.notify();
        }
    }

    fn show(&mut self, shows: Option<&Shows>, now: Instant, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shows) = shows else {
            if self.shown {
                self.shown = false;
                window.resize(size(RESTING, RESTING));
                window.set_input_region(Some(&[]));
                window.set_keyboard_interactivity(KeyboardInteractivity::None);
                set_blur_region(window, &[]);
                Stage::hide_screen(&self.screen, false, window, cx);
                self.sent = None;
            }
            return;
        };
        let own = if shows.video { 1.0 } else { 0.0 };
        if !self.shown {
            self.shown = true;
            Stage::hide_screen(&self.screen, true, window, cx);
            window.resize(self.screen.size);
            window.set_input_region(None);
            window.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            window.focus(&self.focus, cx);
            let start = if shows.switched { 1.0 } else { 0.0 };
            self.grown = Eased::lasting(start, DURATION_PANEL, now);
            self.grown.set_target(1.0, now);
            self.faded = Eased::lasting(start, DURATION_FADE, now);
            self.faded.set_target(1.0, now);
            let from = if shows.switched { 1.0 - own } else { own };
            self.knob = Eased::lasting(from, DURATION_PANEL, now);
            self.sounds = Eased::lasting(from, DURATION_PANEL, now);
            self.video = shows.video;
        }
        self.video = shows.video;
        self.knob.set_target(own, now);
        self.sounds.set_target(own, now);
    }

    fn follow_selection(&mut self, selection: Entity<Selection>, cx: &mut Context<Self>) {
        let Some(kind) = self.capture.upgrade().map(|capture| capture.read(cx).kind()) else { return };
        let selected = selection.read(cx).on_screen(&self.screen, kind);
        if selected != self.selected {
            self.selected = selected;
            cx.notify();
        }
    }

    fn with_capture(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Capture, &mut Context<Capture>)) {
        if let Some(capture) = self.capture.upgrade() {
            capture.update(cx, act);
        }
    }

    fn picking(&self, cx: &App) -> Option<Shows> {
        let capture = self.capture.upgrade()?;
        capture.read(cx).picking(&self.screen.name).map(Shows::from)
    }

    fn key(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => {
                self.with_capture(cx, |capture, cx| capture.cancel(cx));
                cx.stop_propagation();
            }
            "enter" if self.video => {
                self.with_capture(cx, |capture, cx| capture.record_selection(cx));
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn press(&mut self, event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let at = event.position + self.screen.origin;
        self.with_capture(cx, |capture, cx| capture.press(at, cx));
    }

    fn cancel(&mut self, _event: &MouseDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.with_capture(cx, |capture, cx| {
            if !capture.selection.read(cx).is_recorded() {
                capture.cancel(cx);
            }
        });
    }

    fn follow_drag(capture: WeakEntity<Capture>, origin: gpui::Point<Pixels>) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                let moved = capture.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = moved.update(cx, |capture, cx| capture.follow_pointer(event.position + origin, cx));
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = capture.update(cx, Capture::release);
                    }
                });
            },
        )
    }

    fn ask(this: WeakEntity<Self>) -> impl Fn(Ask, &mut Window, &mut App) + Clone + 'static {
        move |ask, _, cx| {
            let _ = this.update(cx, |picker, cx| {
                picker.with_capture(cx, |capture, cx| capture.asked(ask, cx));
            });
        }
    }

    fn record_click(this: WeakEntity<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
        move |_, _, cx| {
            cx.stop_propagation();
            let _ = this.update(cx, |picker, cx| picker.with_capture(cx, |capture, cx| capture.record_selection(cx)));
        }
    }

    fn blur(&mut self, glass: Bounds<Pixels>, window: &Window) {
        if self.sent != Some(glass) {
            set_blur_region(window, &[Shape::new(glass, glass.size.height / 2.0)]);
            self.sent = Some(glass);
        }
    }

    fn log_frame(&mut self, moving: bool, now: Instant) {
        if let Some(frames) = &mut self.frames {
            for line in frames.frame(moving, now) {
                eprintln!("INFO nova-ui: {line}");
            }
        }
    }
}

impl Render for PickerWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let picking = self.picking(cx);
        self.show(picking.as_ref(), now, window, cx);
        let Some(shows) = picking else {
            self.log_frame(false, now);
            return div().into_any_element();
        };
        let selected = self.selected.clone();
        let screen = self.screen.size;
        let layout = Layout::of(shows.can_switch, shows.video, window);
        let (grown, shown) = (self.grown.value(now), self.faded.value(now));
        let (knob, sounds) = (self.knob.value(now), self.sounds.value(now));
        let scale = window.scale_factor();
        let glass = on_pixels(layout.bounds(screen.width, grown, sounds), scale);
        self.blur(glass, window);
        let moving = [&self.grown, &self.faded, &self.knob, &self.sounds].iter().any(|eased| !eased.settled(now));
        if moving {
            window.request_animation_frame();
        }
        self.log_frame(moving, now);

        let whole = bounds(point(px(0.0), px(0.0)), screen);
        let clear = match (selected.recorded, shows.mode) {
            (Some(recorded), _) => Some(recorded),
            (None, CaptureMode::Screen) => selected.pointer.then_some(whole),
            (None, CaptureMode::Region) => selected.part,
        };
        let theme = Theme::of(cx);
        let pieces = around(clear.unwrap_or_default(), screen, scale);
        let mut root = div()
            .id("picker")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .body_text(cx)
            .cursor(CursorStyle::Crosshair)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::cancel))
            .child(Self::follow_drag(self.capture.clone(), self.screen.origin))
            .children(shows.frame.as_ref().map(|frame| frame_around(frame, glass, screen, scale)).unwrap_or_default())
            .children(pieces.iter().filter(|piece| !piece.is_empty()).map(|piece| rect(*piece).bg(veil())));
        if let Some(clear) = clear.filter(|clear| !clear.is_empty()) {
            root =
                root.child(rect(on_pixels(clear, scale).dilate(OUTLINE)).border(OUTLINE).border_color(theme.primary));
        }
        if let Some((region, part)) = selected.label
            && let Some(capture) = self.capture.upgrade()
        {
            root = root.child(badge(capture.read(cx).label(region, cx), part, screen, window, cx));
        }
        if let Some(region) = selected.ready.filter(|_| shows.video) {
            root = root.child(
                record_button(region, screen, window, cx)
                    .on_mouse_down(MouseButton::Left, Self::record_click(cx.weak_entity())),
            );
        }
        if let Some(recorded) = selected.recorded.filter(|_| shows.countdown > 0) {
            root = root.child(count(shows.countdown, recorded, cx));
        }
        let look = Look {
            glass,
            grown,
            shown,
            mode: shows.mode,
            video: shows.video,
            knob,
            sounds,
            desktop_audio: shows.desktop_audio,
            mic_audio: shows.mic_audio,
            busy: shows.busy || selected.recorded.is_some(),
        };
        let behind = Stage::behind(&self.screen, EDGES, window, cx);
        root.child(toolbar(&layout, &look, behind, Self::ask(cx.weak_entity()), cx)).into_any_element()
    }
}

fn rect(at: Bounds<Pixels>) -> gpui::Div {
    div().absolute().left(at.origin.x).top(at.origin.y).w(at.size.width).h(at.size.height)
}

fn frame_around(frame: &Frame, glass: Bounds<Pixels>, screen: gpui::Size<Pixels>, scale: f32) -> Vec<AnyElement> {
    around(glass, screen, scale)
        .into_iter()
        .filter(|piece| !piece.is_empty())
        .map(|piece| {
            rect(piece)
                .overflow_hidden()
                .child(
                    img(Arc::<RenderImage>::clone(&frame.image))
                        .absolute()
                        .left(-piece.origin.x)
                        .top(-piece.origin.y)
                        .w(screen.width)
                        .h(screen.height),
                )
                .into_any_element()
        })
        .collect()
}

fn text_width(text: &str, family: nova_look::Family, weight: FontWeight, size: Pixels, window: &Window) -> Pixels {
    let mut face = gpui::font(family);
    face.weight = weight;
    let run = TextRun {
        len: text.len(),
        font: face,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(SharedString::from(text.to_owned()), size, &[run], None).width
}

fn badge(label: String, region: Bounds<Pixels>, screen: gpui::Size<Pixels>, window: &Window, cx: &App) -> AnyElement {
    let theme = Theme::of(cx);
    let text = text_width(&label, FONT_MONO, FontWeight::NORMAL, FONT_SIZE_SMALL, window);
    let item = size(text + CHIP_PAD * 2.0, BADGE_HEIGHT);
    let at = under_region(region, item, screen, GAP);
    rect(bounds(at, item))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme.surface())
        .font_family(FONT_MONO)
        .text_size(FONT_SIZE_SMALL)
        .text_color(theme.fg)
        .child(label)
        .into_any_element()
}

fn record_button(
    region: Bounds<Pixels>,
    screen: gpui::Size<Pixels>,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let theme = Theme::of(cx);
    let (record, enter) = ("Record", "Enter");
    let width = RECORD_DOT
        + ICON_GAP
        + text_width(record, FONT_SANS, WEIGHT_LABEL, FONT_SIZE, window)
        + ICON_GAP
        + text_width(enter, FONT_MONO, FontWeight::NORMAL, FONT_SIZE_SMALL, window)
        + BUTTON_PAD * 2.0;
    let item = size(width, BUTTON_HEIGHT);
    let mut at = under_region(region, item, screen, GAP);
    at.x = at.x.min(screen.width - width).max(px(0.0));
    let raised = theme.surface_raised();
    rect(bounds(at, item))
        .id("record")
        .flex()
        .items_center()
        .justify_center()
        .gap(ICON_GAP)
        .rounded_full()
        .bg(theme.surface())
        .hover(move |style| style.bg(raised))
        .cursor(CursorStyle::PointingHand)
        .child(div().flex_none().size(RECORD_DOT).rounded_full().bg(theme.error))
        .child(div().font_weight(WEIGHT_LABEL).text_color(theme.fg).child(record))
        .child(div().font_family(FONT_MONO).text_size(FONT_SIZE_SMALL).text_color(theme.fg_dim()).child(enter))
}

fn count(countdown: u32, recorded: Bounds<Pixels>, cx: &App) -> AnyElement {
    let theme = Theme::of(cx);
    let number = countdown.to_string();
    let text = |color, dx: f32, dy: f32| {
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .left(px(dx))
            .top(px(dy))
            .right(px(-dx))
            .bottom(px(-dy))
            .text_color(color)
            .child(number.clone())
    };
    let mut drawn = rect(recorded).font_family(FONT_SANS).text_size(FONT_SIZE_COUNTDOWN).font_weight(WEIGHT_TITLE);
    for (dx, dy) in
        [(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)]
    {
        drawn = drawn.child(text(veil(), dx, dy));
    }
    drawn.child(text(theme.fg, 0.0, 0.0)).into_any_element()
}
