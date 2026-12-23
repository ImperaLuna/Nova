use gpui::{Bounds, Pixels, Point, Size, bounds, point, px, size};
use nova_recording_api::LayoutRect;
use nova_screenshot_api::{CaptureRegion, PlacedFrame};
use std::ops::Range;
use std::time::{Duration, Instant};

pub fn region(from: Point<Pixels>, to: Point<Pixels>) -> Bounds<Pixels> {
    bounds(point(from.x.min(to.x), from.y.min(to.y)), size((to.x - from.x).abs(), (to.y - from.y).abs()))
}

pub fn is_click(region: Bounds<Pixels>, min_drag: Pixels) -> bool {
    region.size.width < min_drag || region.size.height < min_drag
}

pub fn screen_at(at: Point<Pixels>, screens: &[Bounds<Pixels>]) -> Option<usize> {
    let away = |screen: &Bounds<Pixels>| {
        let off = at - keep_on(at, *screen);
        f32::from(off.x).hypot(f32::from(off.y))
    };
    screens.iter().position(|screen| screen.contains(&at)).or_else(|| {
        let nearest = screens.iter().enumerate().min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b)));
        nearest.map(|(index, _)| index)
    })
}

pub fn keep_on(at: Point<Pixels>, screen: Bounds<Pixels>) -> Point<Pixels> {
    at.max(&screen.origin).min(&screen.bottom_right())
}

pub fn clip(layout: Bounds<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
    let [near, far] = [layout.origin, layout.bottom_right()].map(|corner| keep_on(corner, screen) - screen.origin);
    Bounds::from_corners(near, far)
}

pub fn part_on(layout: Bounds<Pixels>, screen: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
    Some(clip(layout, screen)).filter(|part| !part.is_empty())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenFrame {
    pub output: String,
    pub on_layout: Bounds<Pixels>,
    pub pixels: Size<u32>,
}

impl ScreenFrame {
    fn scale(&self) -> f32 {
        let width = f32::from(self.on_layout.size.width);
        if width > 0.0 { self.pixels.width as f32 / width } else { 1.0 }
    }

    fn placed(&self, origin: Point<Pixels>, scale: f32) -> PlacedFrame {
        let edge = |value: Pixels, origin: Pixels| (f32::from(value - origin) * scale).round() as i32;
        let (near, far) = (self.on_layout.origin, self.on_layout.bottom_right());
        let (x, y) = (edge(near.x, origin.x), edge(near.y, origin.y));
        let size = if self.scale() == scale {
            self.pixels
        } else {
            size(edge(far.x, origin.x).abs_diff(x), edge(far.y, origin.y).abs_diff(y))
        };
        PlacedFrame { output: self.output.clone(), x, y, width: size.width, height: size.height }
    }
}

pub fn saved(region: Bounds<Pixels>, screens: &[ScreenFrame]) -> Option<CaptureRegion> {
    let mut under: Vec<&ScreenFrame> =
        screens.iter().filter(|screen| part_on(region, screen.on_layout).is_some()).collect();
    if under.is_empty() {
        let places: Vec<Bounds<Pixels>> = screens.iter().map(|screen| screen.on_layout).collect();
        under.push(&screens[screen_at(region.origin, &places)?]);
    }
    let densest = under.iter().max_by(|a, b| a.scale().total_cmp(&b.scale()))?;
    let (origin, scale) = (densest.on_layout.origin, densest.scale());
    let mut frames: Vec<PlacedFrame> = under.iter().map(|screen| screen.placed(origin, scale)).collect();

    let (near, far) = (region.origin - origin, region.bottom_right() - origin);
    let across = covered(near.x, far.x, scale, frames.iter().map(|frame| (frame.x, frame.width)))?;
    let down = covered(near.y, far.y, scale, frames.iter().map(|frame| (frame.y, frame.height)))?;
    for frame in &mut frames {
        frame.x -= across.start;
        frame.y -= down.start;
    }
    Some(CaptureRegion { width: across.len() as u32, height: down.len() as u32, frames })
}

fn covered(near: Pixels, far: Pixels, scale: f32, frames: impl Iterator<Item = (i32, u32)>) -> Option<Range<i32>> {
    let (first, last) = frames
        .map(|(start, length)| (start, start.saturating_add_unsigned(length)))
        .reduce(|(first, last), (start, end)| (first.min(start), last.max(end)))?;
    let start = (f32::from(near) * scale).floor() as i32;
    let end = (f32::from(far) * scale).ceil() as i32;
    Some(start.clamp(first, last)..end.clamp(first, last))
}

pub fn to_layout(region: Bounds<Pixels>, origin: Point<Pixels>) -> LayoutRect {
    let (x, y) = (f32::from(region.origin.x), f32::from(region.origin.y));
    let (left, top) = (x.ceil(), y.ceil());
    let width = ((x + f32::from(region.size.width)).floor() - left).max(0.0) as u32;
    let height = ((y + f32::from(region.size.height)).floor() - top).max(0.0) as u32;
    LayoutRect {
        x: (f32::from(origin.x) + left) as i32,
        y: (f32::from(origin.y) + top) as i32,
        width: width - width % 2,
        height: height - height % 2,
    }
}

pub fn clock(ms: u64) -> String {
    let total = ms / 1000;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

pub fn marks(region: Bounds<Pixels>, gap: Pixels, length: Pixels, width: Pixels) -> [Bounds<Pixels>; 8] {
    let outer = region.dilate(gap);
    let (left, top) = (outer.origin.x, outer.origin.y);
    let (right, bottom) = (left + outer.size.width, top + outer.size.height);
    let arm = length + width;
    let across = |x: Pixels, y: Pixels| bounds(point(x, y), size(arm, width));
    let down = |x: Pixels, y: Pixels| bounds(point(x, y), size(width, arm));
    [
        across(left - width, top - width),
        down(left - width, top - width),
        across(right - length, top - width),
        down(right, top - width),
        across(left - width, bottom),
        down(left - width, bottom - length),
        across(right - length, bottom),
        down(right, bottom - length),
    ]
}

pub fn contain(picture: Size<u32>, room: Size<Pixels>) -> Size<Pixels> {
    if picture.width == 0 || picture.height == 0 {
        return size(px(0.0), px(0.0));
    }
    let scale = (f32::from(room.width) / picture.width as f32).min(f32::from(room.height) / picture.height as f32);
    size(px(picture.width as f32 * scale), px(picture.height as f32 * scale))
}

pub fn size_label(width: u32, height: u32) -> String {
    format!("{width} × {height}")
}

pub fn folder_label(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let end = parts.len().saturating_sub(1);
    parts[end.saturating_sub(2)..end].join("/")
}

pub fn under_region(region: Bounds<Pixels>, item: Size<Pixels>, screen: Size<Pixels>, gap: Pixels) -> Point<Pixels> {
    let x = (region.origin.x + region.size.width - item.width).max(px(0.0));
    let bottom = region.origin.y + region.size.height;
    let below = bottom + gap;
    let y = if below + item.height <= screen.height { below } else { (bottom - item.height - gap).max(px(0.0)) };
    point(x, y)
}

// GPUI rounds a box's top and height to device pixels separately, so boxes meeting on a fractional edge overlap:
// https://github.com/ImperaLuna/gpui/blob/5445e6348ff1a76dc67a043eef18b8e8d1af3692/crates/gpui/src/taffy.rs#L587-L589
pub fn on_pixels(region: Bounds<Pixels>, scale: f32) -> Bounds<Pixels> {
    let edge = |value: Pixels, round: fn(f32) -> f32| px(round(f32::from(value) * scale) / scale);
    let near = point(edge(region.origin.x, f32::floor), edge(region.origin.y, f32::floor));
    let far = point(
        edge(region.origin.x + region.size.width, f32::ceil),
        edge(region.origin.y + region.size.height, f32::ceil),
    );
    Bounds::from_corners(near, far)
}

pub fn around(clear: Bounds<Pixels>, screen: Size<Pixels>, scale: f32) -> [Bounds<Pixels>; 4] {
    let clear = if clear.is_empty() { clear } else { on_pixels(clear, scale) };
    let zero = px(0.0);
    let (top, bottom) = (clear.origin.y, clear.origin.y + clear.size.height);
    let (left, right) = (clear.origin.x, clear.origin.x + clear.size.width);
    let piece = |x: Pixels, y: Pixels, width: Pixels, height: Pixels| {
        bounds(point(x, y), size(width.max(zero), height.max(zero)))
    };
    [
        piece(zero, zero, screen.width, top),
        piece(zero, bottom, screen.width, screen.height - bottom),
        piece(zero, top, left, clear.size.height),
        piece(right, top, screen.width - right, clear.size.height),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Countdown {
    duration: Duration,
    spent: Duration,
    since: Option<Instant>,
}

impl Countdown {
    pub fn start(duration: Duration, now: Instant) -> Self {
        Self { duration, spent: Duration::ZERO, since: Some(now) }
    }

    pub fn set_held(&mut self, held: bool, now: Instant) {
        match (held, self.since) {
            (true, Some(since)) => {
                self.spent = (self.spent + now.saturating_duration_since(since)).min(self.duration);
                self.since = None;
            }
            (false, None) => self.since = Some(now),
            _ => {}
        }
    }

    pub fn held(&self) -> bool {
        self.since.is_none()
    }

    pub fn remaining(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return 0.0;
        }
        let running = self.since.map_or(Duration::ZERO, |since| now.saturating_duration_since(since));
        let spent = (self.spent + running).min(self.duration);
        1.0 - spent.as_secs_f32() / self.duration.as_secs_f32()
    }

    pub fn running(&self, now: Instant) -> bool {
        self.since.is_some() && self.remaining(now) > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        bounds(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn a_drag_up_and_left_is_the_same_region_as_down_and_right() {
        let up = region(point(px(50.0), px(40.0)), point(px(10.0), px(10.0)));
        assert_eq!(up, rect(10.0, 10.0, 40.0, 30.0));
        assert_eq!(region(point(px(10.0), px(10.0)), point(px(50.0), px(40.0))), up);
    }

    #[test]
    fn a_region_thinner_than_the_least_drag_either_way_is_a_click() {
        assert!(is_click(rect(0.0, 0.0, 3.0, 100.0), px(4.0)));
        assert!(is_click(rect(0.0, 0.0, 100.0, 3.5), px(4.0)));
        assert!(!is_click(rect(0.0, 0.0, 4.0, 4.0), px(4.0)));
    }

    fn screen(output: &str, on_layout: Bounds<Pixels>, width: u32, height: u32) -> ScreenFrame {
        ScreenFrame { output: output.into(), on_layout, pixels: size(width, height) }
    }

    fn desk() -> [ScreenFrame; 2] {
        [
            screen("DP-1", rect(0.0, 0.0, 2560.0, 1440.0), 2560, 1440),
            screen("DP-2", rect(2560.0, 0.0, 3072.0, 1728.0), 3840, 2160),
        ]
    }

    fn placed(output: &str, x: i32, y: i32, width: u32, height: u32) -> PlacedFrame {
        PlacedFrame { output: output.into(), x, y, width, height }
    }

    #[test]
    fn a_region_on_one_screen_rounds_outward_at_its_scale_and_stays_on_the_frame() {
        let dense = [screen("eDP-1", rect(0.0, 0.0, 1280.0, 800.0), 2560, 1600)];
        let frames = vec![placed("eDP-1", -20, -41, 2560, 1600)];
        let wanted = CaptureRegion { width: 201, height: 100, frames };
        assert_eq!(saved(rect(10.25, 20.5, 100.0, 50.0), &dense), Some(wanted));

        let plain = [screen("DP-1", rect(0.0, 0.0, 2560.0, 1600.0), 2560, 1600)];
        let frames = vec![placed("DP-1", 0, -1590, 2560, 1600)];
        let wanted = CaptureRegion { width: 1395, height: 10, frames };
        assert_eq!(saved(rect(-5.0, 1590.0, 1400.0, 40.0), &plain), Some(wanted));
        assert_eq!(saved(rect(3000.0, 0.0, 10.0, 10.0), &plain).unwrap().width, 0);
        assert_eq!(saved(rect(0.0, 0.0, 10.0, 10.0), &[]), None);
    }

    #[test]
    fn a_region_on_one_of_two_screens_places_that_frame_at_its_own_size() {
        let on = |region| saved(region, &desk()).unwrap();
        let right = on(rect(2703.3, 151.7, 100.0, 100.0));
        assert_eq!((right.width, right.height), (126, 126));
        assert_eq!(right.frames, [placed("DP-2", -179, -189, 3840, 2160)]);
        let whole = CaptureRegion { width: 3840, height: 2160, frames: vec![placed("DP-2", 0, 0, 3840, 2160)] };
        assert_eq!(on(rect(2560.0, 0.0, 3072.0, 1728.0)), whole);
        let whole = CaptureRegion { width: 2560, height: 1440, frames: vec![placed("DP-1", 0, 0, 2560, 1440)] };
        assert_eq!(on(rect(0.0, 0.0, 2560.0, 1440.0)), whole);
    }

    #[test]
    fn a_region_over_two_scales_is_saved_at_the_highest_with_the_frames_side_by_side() {
        let joined = saved(rect(2000.0, 1000.0, 1000.0, 600.0), &desk()).unwrap();
        assert_eq!((joined.width, joined.height), (1250, 750));
        let [left, right] = joined.frames.as_slice() else { panic!("{joined:?}") };
        assert_eq!(*left, placed("DP-1", -2500, -1250, 3200, 1800));
        assert_eq!(*right, placed("DP-2", 700, -1250, 3840, 2160));
        assert_eq!(left.x + left.width as i32, right.x);
    }

    #[test]
    fn a_region_past_the_desktop_ends_at_the_outermost_screens() {
        let past = saved(rect(-100.0, -100.0, 9000.0, 9000.0), &desk()).unwrap();
        assert_eq!((past.width, past.height), (7040, 2160));
        assert_eq!(past.frames, [placed("DP-1", 0, 0, 3200, 1800), placed("DP-2", 3200, 0, 3840, 2160)]);
    }

    #[test]
    fn screens_left_of_and_above_the_first_line_up_too() {
        let desk = [
            screen("DP-1", rect(0.0, 0.0, 1000.0, 1000.0), 1500, 1500),
            screen("DP-2", rect(-1000.0, -200.0, 1000.0, 1000.0), 1000, 1000),
            screen("DP-3", rect(0.0, -1000.0, 1000.0, 1000.0), 1500, 1500),
        ];
        let joined = saved(rect(-10.0, -10.0, 20.0, 20.0), &desk).unwrap();
        assert_eq!((joined.width, joined.height), (30, 30));
        let places: Vec<(i32, i32)> = joined.frames.iter().map(|frame| (frame.x, frame.y)).collect();
        assert_eq!(places, [(15, 15), (-1485, -285), (15, -1485)]);
        assert_eq!((joined.frames[1].width, joined.frames[1].height), (1500, 1500));
    }

    #[test]
    fn each_screen_shows_its_own_part_of_a_region() {
        let [left, right] = desk().map(|screen| screen.on_layout);
        let region = rect(2000.0, 1000.0, 1000.0, 600.0);
        assert_eq!(part_on(region, left), Some(rect(2000.0, 1000.0, 560.0, 440.0)));
        assert_eq!(part_on(region, right), Some(rect(0.0, 1000.0, 440.0, 600.0)));
        assert_eq!(part_on(rect(100.0, 100.0, 2460.0, 50.0), right), None, "it only touches the edge");
    }

    #[test]
    fn the_pointer_is_on_the_screen_under_it_or_the_nearest() {
        let screens = desk().map(|screen| screen.on_layout);
        let at = |x: f32, y: f32| screen_at(point(px(x), px(y)), &screens);
        assert_eq!(at(2559.9, 10.0), Some(0));
        assert_eq!(at(2560.0, 10.0), Some(1));
        assert_eq!(at(100.0, 1600.0), Some(0));
        assert_eq!(at(9000.0, -5.0), Some(1));
        assert_eq!(screen_at(point(px(0.0), px(0.0)), &[]), None);
    }

    #[test]
    fn a_shot_fits_the_card_whole() {
        let room = size(px(330.0), px(184.0));
        assert_eq!(contain(size(1280, 800), room), size(px(294.4), px(184.0)));
        assert_eq!(contain(size(660, 184), room), size(px(330.0), px(92.0)));
        assert_eq!(contain(size(0, 10), room), size(px(0.0), px(0.0)));
    }

    #[test]
    fn labels_read_as_the_card_says_them() {
        assert_eq!(size_label(960, 560), "960 × 560");
        assert_eq!(folder_label("/home/me/Pictures/Screenshots/shot.png"), "Pictures/Screenshots");
        assert_eq!(folder_label("/shot.png"), "");
        assert_eq!(folder_label("/tmp/shot.png"), "tmp");
    }

    #[test]
    fn the_badge_goes_inside_the_region_when_it_would_leave_the_screen() {
        let screen = size(px(1000.0), px(800.0));
        let badge = size(px(80.0), px(26.0));
        let low = under_region(rect(100.0, 600.0, 200.0, 190.0), badge, screen, px(6.0));
        assert_eq!(low, point(px(220.0), px(758.0)));
        let high = under_region(rect(10.0, 10.0, 50.0, 50.0), badge, screen, px(6.0));
        assert_eq!(high, point(px(0.0), px(66.0)));
    }

    #[test]
    fn the_veil_covers_all_but_the_clear_region() {
        let screen = size(px(100.0), px(80.0));
        let [top, bottom, left, right] = around(rect(10.0, 20.0, 30.0, 40.0), screen, 1.0);
        assert_eq!(top, rect(0.0, 0.0, 100.0, 20.0));
        assert_eq!(bottom, rect(0.0, 60.0, 100.0, 20.0));
        assert_eq!(left, rect(0.0, 20.0, 10.0, 40.0));
        assert_eq!(right, rect(40.0, 20.0, 60.0, 40.0));
        let none = around(Bounds::default(), screen, 1.0);
        assert_eq!(none[1], rect(0.0, 0.0, 100.0, 80.0));
    }

    #[test]
    fn veil_pieces_meet_on_whole_device_pixels_at_a_fractional_scale() {
        let scale = 1.25;
        let screen = size(px(2048.0), px(1280.0));
        let [top, bottom, left, right] = around(rect(100.3, 200.1, 968.9, 768.7), screen, scale);
        let device = |value: Pixels| f32::from(value) * scale;
        let whole = |value: Pixels| (device(value) - device(value).round()).abs() < 1e-3;
        for piece in [top, bottom, left, right] {
            assert!(whole(piece.origin.x) && whole(piece.origin.y), "{piece:?}");
            assert!(whole(piece.size.width) && whole(piece.size.height), "{piece:?}");
        }
        assert_eq!(right.origin.y + right.size.height, bottom.origin.y);
        assert_eq!(top.origin.y + top.size.height, right.origin.y);
        let whole = bounds(point(px(0.0), px(0.0)), screen);
        let frame = ScreenFrame { output: "eDP-1".into(), on_layout: whole, pixels: size(2560, 1600) };
        let saved = saved(rect(100.3, 200.1, 968.9, 768.7), &[frame]).unwrap();
        assert_eq!(device(bottom.origin.y).round() as i32, saved.height as i32 - saved.frames[0].y);
        assert_eq!(device(right.origin.x).round() as i32, saved.width as i32 - saved.frames[0].x);
    }

    #[test]
    fn a_recorded_region_is_on_the_layout_and_even() {
        let origin = point(px(1920.0), px(0.0));
        assert_eq!(
            to_layout(rect(10.5, 20.0, 101.0, 51.9), origin),
            LayoutRect { x: 1931, y: 20, width: 100, height: 50 }
        );
        assert_eq!(to_layout(rect(0.0, 0.0, 1.0, 1.0), point(px(0.0), px(0.0))).width, 0);
    }

    #[test]
    fn a_recording_s_length_reads_as_a_clock() {
        assert_eq!(clock(7_900), "0:07");
        assert_eq!(clock(754_000), "12:34");
        assert_eq!(clock(3_723_000), "1:02:03");
    }

    #[test]
    fn the_marks_sit_outside_the_region_s_corners() {
        let region = rect(100.0, 100.0, 200.0, 100.0);
        let marks = marks(region, px(4.0), px(18.0), px(3.0));
        assert_eq!(marks[0], rect(93.0, 93.0, 21.0, 3.0));
        assert_eq!(marks[1], rect(93.0, 93.0, 3.0, 21.0));
        assert_eq!(marks[6], rect(286.0, 204.0, 21.0, 3.0));
        assert_eq!(marks[7], rect(304.0, 186.0, 3.0, 21.0));
        assert!(marks.iter().all(|mark| !mark.intersects(&region)));
    }

    #[test]
    fn a_held_countdown_keeps_its_time() {
        let start = Instant::now();
        let mut countdown = Countdown::start(Duration::from_secs(6), start);
        assert!((countdown.remaining(start + Duration::from_secs(3)) - 0.5).abs() < 1e-4);
        countdown.set_held(true, start + Duration::from_secs(3));
        assert!(!countdown.running(start + Duration::from_secs(60)));
        assert!((countdown.remaining(start + Duration::from_secs(60)) - 0.5).abs() < 1e-4);
        assert!(countdown.held());
        countdown.set_held(false, start + Duration::from_secs(60));
        assert!(countdown.running(start + Duration::from_secs(62)));
        assert_eq!(countdown.remaining(start + Duration::from_secs(63)), 0.0);
        assert!(!countdown.running(start + Duration::from_secs(63)));
    }
}
