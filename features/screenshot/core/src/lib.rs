mod join;

use nova_base::files::rename_new;
use nova_base::lock;
use nova_hub::{ClientId, Hub};
use nova_log::Logger;
use nova_process::child;
use nova_screenshot_api::{CaptureFrame, CaptureRegion, Event, SavedScreenshot, ScreenshotAction};
use serde::Deserialize;
use std::collections::VecDeque;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const FEATURE_ID: &str = "screenshot";

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ScreenshotConfig {
    #[serde(default)]
    pub folder: Option<String>,
}

impl ScreenshotConfig {
    pub fn folder(&self) -> Result<PathBuf, String> {
        nova_settings::folder("screenshot", self.folder.as_deref(), || {
            nova_paths::user_dir("PICTURES", "Pictures").join(DEFAULT_FOLDER)
        })
    }
}

const DEFAULT_FOLDER: &str = "Screenshots";
const LOG_SOURCE: &str = "screenshot";

const GRIM: &str = "grim";
const WL_COPY: &str = "wl-copy";
const TOOL_TIMEOUT: Duration = Duration::from_secs(3);
const KEEP_SAVED: usize = 32;
const FRAMES_DIR: &str = "capture";
const FRAMES_DIR_MODE: u32 = 0o700;
const PNG_TYPE: &str = "image/png";
const FRAME_TYPE: [&str; 2] = ["-t", "ppm"];
const FRAME_EXTENSION: &str = "ppm";
const NAME_PREFIX: &str = "Screenshot ";
const NAME_TIME_FORMAT: &str = "%Y-%m-%d %H-%M-%S";
const EXTENSION: &str = "png";

pub struct Screenshots {
    frames_dir: PathBuf,
    path_var: String,
    hub: Arc<Hub>,
    logger: Arc<Logger>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    frames: Option<Vec<CaptureFrame>>,
    saved: VecDeque<SavedScreenshot>,
    next_id: u64,
}

impl Screenshots {
    pub fn new(runtime_dir: &Path, path_var: String, hub: Arc<Hub>, logger: Arc<Logger>) -> Self {
        Self { frames_dir: runtime_dir.join(FRAMES_DIR), path_var, hub, logger, state: Mutex::default() }
    }

    pub fn pick_region(&self, outputs: &[String]) -> Result<(), String> {
        let mut state = lock(&self.state);
        if state.frames.is_some() {
            self.end_capture(&mut state);
            return Ok(());
        }
        if outputs.is_empty() {
            return Err("there's no screen to capture".into());
        }
        let frames = self.freeze(outputs)?;
        if self.hub.publish(&Event::Capture { frames: frames.clone() }) == 0 {
            remove_frames(&frames);
            return Err("the UI isn't connected to novad, so there's nothing to pick a region with".into());
        }
        state.frames = Some(frames);
        Ok(())
    }

    pub fn take_screen(&self, output: Option<&str>, folder: &Path) -> Result<(), String> {
        let mut state = lock(&self.state);
        let frame = self.frames_dir.join(format!("screen.{FRAME_EXTENSION}"));
        self.make_frames_dir()?;
        let mut args: Vec<String> = FRAME_TYPE.map(String::from).to_vec();
        if let Some(output) = output {
            args.extend(["-o".to_string(), checked_output(output)?.to_string()]);
        }
        args.push(frame.display().to_string());
        let captured = self.run(GRIM, &args, None).and_then(|()| read(&frame));
        let _ = std::fs::remove_file(&frame);
        let image = Image::from_ppm(&captured?)?;
        self.keep(&mut state, &image, folder)
    }

    pub fn save_region(&self, region: &CaptureRegion, folder: &Path) -> Result<(), String> {
        let mut state = lock(&self.state);
        let image = joined(state.frames.as_ref().ok_or("no region is being picked")?, region)?;
        let path = write(&image, folder)?;
        self.end_capture(&mut state);
        self.announce(&mut state, &path, &image)
    }

    pub fn cancel(&self) {
        let mut state = lock(&self.state);
        if state.frames.is_some() {
            self.end_capture(&mut state);
        }
    }

    pub fn send_state(&self, client: ClientId) {
        if let Some(frames) = &lock(&self.state).frames {
            self.hub.send_to(client, &Event::Capture { frames: frames.clone() });
        }
    }

    pub fn act(&self, id: u64, action: ScreenshotAction) -> Result<(), String> {
        let mut state = lock(&self.state);
        let index = state
            .saved
            .iter()
            .position(|shot| shot.id == id)
            .ok_or_else(|| format!("no screenshot {id} (it's from before novad started, or deleted)"))?;
        let path = PathBuf::from(&state.saved[index].path);
        act_on(&path, action, &self.path_var, &self.logger, LOG_SOURCE)?;
        if action == ScreenshotAction::Delete {
            state.saved.remove(index);
        }
        Ok(())
    }

    fn freeze(&self, outputs: &[String]) -> Result<Vec<CaptureFrame>, String> {
        self.make_frames_dir()?;
        let frames: Vec<CaptureFrame> = outputs
            .iter()
            .map(|output| {
                let path = self.frames_dir.join(format!("{}.{FRAME_EXTENSION}", checked_output(output)?));
                Ok(CaptureFrame { output: output.clone(), path: path.display().to_string() })
            })
            .collect::<Result<_, String>>()?;
        let results: Vec<Result<(), String>> = std::thread::scope(|scope| {
            let running: Vec<_> = frames
                .iter()
                .map(|frame| {
                    let args = [
                        FRAME_TYPE[0].into(),
                        FRAME_TYPE[1].into(),
                        "-o".into(),
                        frame.output.clone(),
                        frame.path.clone(),
                    ];
                    scope.spawn(move || self.run(GRIM, &args, None))
                })
                .collect();
            running
                .into_iter()
                .map(|thread| thread.join().unwrap_or_else(|_| Err("grim's thread panicked".into())))
                .collect()
        });
        if let Some(Err(e)) = results.into_iter().find(Result::is_err) {
            remove_frames(&frames);
            return Err(e);
        }
        Ok(frames)
    }

    fn keep(&self, state: &mut State, image: &Image, folder: &Path) -> Result<(), String> {
        let path = write(image, folder)?;
        self.announce(state, &path, image)
    }

    fn announce(&self, state: &mut State, path: &Path, image: &Image) -> Result<(), String> {
        let (width, height) = (image.width, image.height);
        self.logger.info(LOG_SOURCE, &format!("saved {} ({width}x{height})", path.display()));
        let copied = std::fs::File::open(path)
            .map_err(|e| format!("can't read {} back: {e}", path.display()))
            .and_then(|file| self.run(WL_COPY, &["--type".into(), PNG_TYPE.into()], Some(file)));
        if let Err(e) = &copied {
            self.logger.warn(LOG_SOURCE, &format!("saved, but couldn't copy it: {e}"));
        }
        state.next_id += 1;
        let shot = SavedScreenshot {
            id: state.next_id,
            path: path.display().to_string(),
            width,
            height,
            copied: copied.is_ok(),
        };
        if state.saved.len() == KEEP_SAVED {
            state.saved.pop_front();
        }
        state.saved.push_back(shot.clone());
        self.hub.publish(&Event::ScreenshotSaved(shot));
        Ok(())
    }

    fn end_capture(&self, state: &mut State) {
        if let Some(frames) = state.frames.take() {
            remove_frames(&frames);
        }
        self.hub.publish(&Event::CaptureEnded);
    }

    fn make_frames_dir(&self) -> Result<(), String> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(FRAMES_DIR_MODE)
            .create(&self.frames_dir)
            .map_err(|e| format!("can't make {}: {e}", self.frames_dir.display()))
    }

    fn run(&self, program: &str, args: &[String], stdin: Option<std::fs::File>) -> Result<(), String> {
        let errors_readable = program != WL_COPY;
        let mut child = Command::new(program)
            .args(args)
            .env("PATH", &self.path_var)
            .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
            .stdout(Stdio::null())
            .stderr(if errors_readable { Stdio::piped() } else { Stdio::null() })
            .spawn()
            .map_err(|e| format!("can't run {program}: {e}"))?;
        let errors = child::drain(child.stderr.take());
        let status = match child::wait_within(&mut child, TOOL_TIMEOUT) {
            Ok(Some(status)) => status,
            Ok(None) => {
                child::kill_and_reap(&mut child);
                return Err(format!("{program} didn't finish within {} s", TOOL_TIMEOUT.as_secs()));
            }
            Err(e) => {
                child::kill_and_reap(&mut child);
                return Err(format!("{program} couldn't be waited on: {e}"));
            }
        };
        let message = errors.text();
        match status.success() {
            true => Ok(()),
            false => Err(format!("{program} failed ({status}): {}", message.trim())),
        }
    }
}

pub fn act_on(
    path: &Path,
    action: ScreenshotAction,
    path_var: &str,
    logger: &Arc<Logger>,
    log_source: &str,
) -> Result<(), String> {
    match action {
        ScreenshotAction::Open => nova_apps::open(path, path_var, logger),
        ScreenshotAction::Folder => nova_apps::open(path.parent().unwrap_or(Path::new("/")), path_var, logger),
        ScreenshotAction::Delete => {
            match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    return Err(format!("can't delete {}: {e}", path.display()));
                }
                _ => {}
            }
            logger.info(log_source, &format!("deleted {}", path.display()));
            Ok(())
        }
    }
}

fn checked_output(output: &str) -> Result<&str, String> {
    let safe = !output.is_empty() && !output.starts_with('.') && !output.contains(['/', '\0']);
    safe.then_some(output).ok_or_else(|| format!("odd output name {output:?}"))
}

fn remove_frames(frames: &[CaptureFrame]) {
    for frame in frames {
        let _ = std::fs::remove_file(&frame.path);
    }
}

fn joined(frames: &[CaptureFrame], region: &CaptureRegion) -> Result<Image, String> {
    if region.frames.len() > frames.len() {
        return Err(format!("{} frames are placed, but {} were captured", region.frames.len(), frames.len()));
    }
    let mut image = Image::black(region)?;
    let mut drawn = false;
    for placed in &region.frames {
        let output = &placed.output;
        let frame =
            frames.iter().find(|frame| frame.output == *output).ok_or_else(|| format!("{output:?} wasn't captured"))?;
        drawn |= image.draw(&Image::from_ppm(&read(Path::new(&frame.path))?)?, placed);
    }
    drawn.then_some(image).ok_or_else(|| "the region isn't on any captured screen".into())
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("can't read {}: {e}", path.display()))
}

struct Image {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

const RGB: usize = 3;
const PPM_MAGIC: &str = "P6";
const PPM_MAX_VALUE: &str = "255";

impl Image {
    fn from_ppm(ppm: &[u8]) -> Result<Self, String> {
        let odd = || "odd frame: not an 8-bit binary PPM".to_string();
        let mut fields = Vec::new();
        let mut at = 0;
        while fields.len() < 4 {
            while ppm.get(at).is_some_and(u8::is_ascii_whitespace) {
                at += 1;
            }
            let start = at;
            while ppm.get(at).is_some_and(|byte| !byte.is_ascii_whitespace()) {
                at += 1;
            }
            let field = ppm.get(start..at).filter(|field| !field.is_empty()).ok_or_else(odd)?;
            fields.push(std::str::from_utf8(field).map_err(|_| odd())?);
            at += 1;
        }
        let parse = |field: &str| field.parse::<u32>().map_err(|_| odd());
        if fields[0] != PPM_MAGIC || fields[3] != PPM_MAX_VALUE {
            return Err(odd());
        }
        let (width, height) = (parse(fields[1])?, parse(fields[2])?);
        let size = width as usize * height as usize * RGB;
        let rgb = ppm.get(at..at + size).ok_or_else(|| format!("the {width}x{height} frame is cut short"))?;
        Ok(Self { width, height, rgb: rgb.to_vec() })
    }

    fn to_png(&self) -> Result<Vec<u8>, String> {
        let failed = |e: png::EncodingError| format!("can't encode the shot: {e}");
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(failed)?;
        writer.write_image_data(&self.rgb).map_err(failed)?;
        writer.finish().map_err(failed)?;
        Ok(out)
    }
}

fn write(image: &Image, folder: &Path) -> Result<PathBuf, String> {
    save(&image.to_png()?, folder)
}

fn save(png: &[u8], folder: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("can't make {}: {e}", folder.display()))?;
    let stamp = time_stamp();
    let temporary = folder.join(format!(".{NAME_PREFIX}{stamp}.{}.tmp", std::process::id()));
    std::fs::write(&temporary, png).map_err(|e| format!("can't write {}: {e}", temporary.display()))?;
    let result = place(&temporary, &folder.join(format!("{NAME_PREFIX}{stamp}")), EXTENSION);
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

pub fn time_stamp() -> String {
    jiff::Zoned::now().strftime(NAME_TIME_FORMAT).to_string()
}

pub fn place(temporary: &Path, stem: &Path, extension: &str) -> Result<PathBuf, String> {
    (1..)
        .map(|n| match n {
            1 => PathBuf::from(format!("{}.{extension}", stem.display())),
            n => PathBuf::from(format!("{} ({n}).{extension}", stem.display())),
        })
        .find_map(|path| match rename_new(temporary, &path) {
            Ok(()) => Some(Ok(path)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
            Err(e) => Some(Err(format!("can't save {}: {e}", path.display()))),
        })
        .unwrap_or_else(|| Err("no free file name".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_carrier::log::LogLevel;
    use nova_hub::{ClientQueue, Outgoing};
    use nova_screenshot_api::PlacedFrame;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::sync::mpsc::Receiver;
    use std::time::Instant;

    const FRAME_WIDTH: u32 = 8;
    const FRAME_HEIGHT: u32 = 6;

    struct Fixture {
        dir: nova_test_support::TempDir,
        screenshots: Screenshots,
        hub: Arc<Hub>,
        ui: Receiver<Outgoing>,
        _ui_stream: UnixStream,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = nova_test_support::TempDir::new(&format!("screenshot-{name}"));
            let bin = dir.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            for output in ["DP-1", "HDMI-A-1"] {
                std::fs::write(dir.join(format!("{output}.ppm")), frame(output)).unwrap();
            }
            fake(
                &bin,
                GRIM,
                &format!(
                    "[ \"$1 $2\" = \"-t ppm\" ] || {{ echo \"not asked for ppm\" >&2; exit 1; }}; shift 2\n\
                     output=DP-1\nif [ \"$1\" = -o ]; then output=$2; shift 2; fi\n\
                     [ -f {dir}/$output.ppm ] || {{ echo \"unknown output $output\" >&2; exit 1; }}\n\
                     cp {dir}/$output.ppm \"$1\"",
                    dir = dir.display()
                ),
            );
            fake(&bin, WL_COPY, &format!("cat > {}/clipboard", dir.display()));
            let hub = Arc::new(Hub::default());
            let logger = Arc::new(Logger::open(&dir.join("logs"), LogLevel::Debug, false, Arc::clone(&hub)).unwrap());
            let (ui_stream, other_end) = UnixStream::pair().unwrap();
            let (queue, ui) = ClientQueue::new(&other_end).unwrap();
            let id = hub.register(queue);
            hub.subscribe(id, nova_screenshot_api::TOPIC);
            let path_var = nova_test_support::fake_path(&bin, &["cp", "cat", "sleep"]);
            let screenshots = Screenshots::new(&dir.join("runtime"), path_var, Arc::clone(&hub), logger);
            Self { dir, screenshots, hub, ui, _ui_stream: ui_stream }
        }

        fn folder(&self) -> PathBuf {
            self.dir.join("Pictures/Screenshots")
        }

        fn events(&self) -> Vec<serde_json::Value> {
            self.ui
                .try_iter()
                .filter_map(|message| match message {
                    Outgoing::Line(line) => serde_json::from_str(&line).ok(),
                    Outgoing::Flushed(_) => None,
                })
                .collect()
        }

        fn saved(&self) -> Vec<PathBuf> {
            let mut saved: Vec<PathBuf> =
                std::fs::read_dir(self.folder()).unwrap().map(|entry| entry.unwrap().path()).collect();
            saved.sort();
            saved
        }
    }

    fn fake(bin: &Path, name: &str, body: &str) {
        nova_test_support::write_program(bin, name, body);
    }

    fn frame(output: &str) -> Vec<u8> {
        let mut ppm = format!("P6\n{FRAME_WIDTH} {FRAME_HEIGHT}\n255\n").into_bytes();
        for y in 0..FRAME_HEIGHT {
            for x in 0..FRAME_WIDTH {
                ppm.extend([output.as_bytes()[0], x as u8, y as u8]);
            }
        }
        ppm
    }

    fn decode(png: &[u8]) -> (u32, u32, Vec<[u8; 3]>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        let pixels = pixels[..info.buffer_size()].chunks(3).map(|pixel| pixel.try_into().unwrap()).collect();
        (info.width, info.height, pixels)
    }

    fn outputs() -> Vec<String> {
        vec!["DP-1".into(), "HDMI-A-1".into()]
    }

    fn region(output: &str, x: u32, y: u32, width: u32, height: u32) -> CaptureRegion {
        let frame = PlacedFrame {
            output: output.into(),
            x: -(x as i32),
            y: -(y as i32),
            width: FRAME_WIDTH,
            height: FRAME_HEIGHT,
        };
        CaptureRegion { width, height, frames: vec![frame] }
    }

    #[test]
    fn a_picked_region_is_cut_from_the_frozen_frame_saved_and_copied() {
        let fixture = Fixture::new("region");
        fixture.screenshots.pick_region(&outputs()).unwrap();
        let events = fixture.events();
        assert_eq!(events.len(), 1, "{events:?}");
        let frames = &events[0]["data"]["frames"];
        assert_eq!(frames.as_array().unwrap().len(), 2, "{events:?}");
        let runtime = fixture.dir.join("runtime").join(FRAMES_DIR);
        assert_eq!(std::fs::metadata(&runtime).unwrap().permissions().mode() & 0o777, FRAMES_DIR_MODE);

        fixture.screenshots.save_region(&region("HDMI-A-1", 2, 1, 3, 2), &fixture.folder()).unwrap();
        let saved = fixture.saved();
        assert_eq!(saved.len(), 1, "{saved:?}");
        let png = std::fs::read(&saved[0]).unwrap();
        let (width, height, pixels) = decode(&png);
        assert_eq!((width, height), (3, 2));
        assert_eq!(pixels[0], [b'H', 2, 1]);
        assert_eq!(pixels[5], [b'H', 4, 2]);
        assert_eq!(std::fs::read(fixture.dir.join("clipboard")).unwrap(), png, "copied as saved");
        assert!(std::fs::read_dir(&runtime).unwrap().next().is_none(), "the frames are removed");

        let events = fixture.events();
        assert_eq!(events[0]["event"], "capture_ended", "{events:?}");
        assert_eq!(events[1]["data"]["path"], saved[0].display().to_string());
        assert_eq!(events[1]["data"]["width"], 3);
    }

    #[test]
    fn a_region_over_two_screens_is_one_image_and_black_where_no_screen_is() {
        let fixture = Fixture::new("joined");
        fixture.screenshots.pick_region(&outputs()).unwrap();
        let mut both = region("DP-1", FRAME_WIDTH - 2, 3, 5, 6);
        both.frames
            .extend(region("HDMI-A-1", 0, 0, 0, 0).frames.into_iter().map(|frame| PlacedFrame { x: 2, ..frame }));
        fixture.screenshots.save_region(&both, &fixture.folder()).unwrap();
        let (width, height, pixels) = decode(&std::fs::read(&fixture.saved()[0]).unwrap());
        assert_eq!((width, height), (5, 6));
        let row = |y: usize| &pixels[y * 5..][..5];
        assert_eq!(row(0), [[b'D', 6, 3], [b'D', 7, 3], [b'H', 0, 0], [b'H', 1, 0], [b'H', 2, 0]]);
        assert_eq!(row(3), [[0; 3], [0; 3], [b'H', 0, 3], [b'H', 1, 3], [b'H', 2, 3]]);
    }

    #[test]
    fn a_region_off_every_captured_screen_is_refused_and_keeps_the_picker() {
        let fixture = Fixture::new("off-frame");
        fixture.screenshots.pick_region(&outputs()).unwrap();
        let refused = |region: &CaptureRegion| fixture.screenshots.save_region(region, &fixture.folder()).unwrap_err();
        assert!(refused(&region("DP-1", FRAME_WIDTH, 0, 4, 4)).contains("isn't on"));
        assert!(refused(&region("eDP-9", 0, 0, 4, 4)).contains("wasn't captured"));
        assert!(refused(&region("DP-1", 0, 0, 4, 0)).contains("can't save"));
        let frames = vec![region("DP-1", 0, 0, 1, 1).frames.remove(0); outputs().len() + 1];
        assert!(refused(&CaptureRegion { width: 1, height: 1, frames }).contains("were captured"));
        fixture.screenshots.save_region(&region("DP-1", 0, 0, 1, 1), &fixture.folder()).unwrap();
        assert_eq!(fixture.saved().len(), 1);
    }

    #[test]
    fn asking_again_or_cancelling_closes_the_picker_without_a_shot() {
        let fixture = Fixture::new("toggle");
        fixture.screenshots.pick_region(&outputs()).unwrap();
        fixture.screenshots.pick_region(&outputs()).unwrap();
        let events = fixture.events();
        assert_eq!(events.last().unwrap()["event"], "capture_ended", "{events:?}");
        let picked = region("DP-1", 0, 0, 1, 1);
        assert!(fixture.screenshots.save_region(&picked, &fixture.folder()).is_err(), "nothing is picked");

        fixture.screenshots.pick_region(&outputs()).unwrap();
        fixture.screenshots.cancel();
        fixture.screenshots.cancel();
        let ended = fixture.events().into_iter().filter(|event| event["event"] == "capture_ended").count();
        assert_eq!(ended, 1, "a second cancel has nothing to close");
        assert!(!fixture.folder().exists(), "no shot was saved");
    }

    #[test]
    fn the_picker_needs_a_ui_and_working_grim() {
        let fixture = Fixture::new("failing");
        let broken = vec!["DP-1".to_string(), "DP-7".to_string()];
        assert!(fixture.screenshots.pick_region(&broken).unwrap_err().contains("unknown output DP-7"));
        let runtime = fixture.dir.join("runtime").join(FRAMES_DIR);
        assert!(std::fs::read_dir(&runtime).unwrap().next().is_none(), "the other frame is removed");
        assert!(fixture.screenshots.pick_region(&["../x".to_string()]).is_err(), "odd output names");

        let lonely = Screenshots::new(
            &fixture.dir.join("lonely"),
            fixture.screenshots.path_var.clone(),
            Arc::new(Hub::default()),
            Arc::clone(&fixture.screenshots.logger),
        );
        assert!(lonely.pick_region(&outputs()).unwrap_err().contains("isn't connected"));
        assert!(lonely.pick_region(&outputs()).is_err(), "and it didn't stay open");
        let _ = &fixture.hub;
    }

    #[test]
    fn a_screen_shot_saves_the_focused_output_without_overwriting() {
        let fixture = Fixture::new("screen");
        fixture.screenshots.take_screen(Some("HDMI-A-1"), &fixture.folder()).unwrap();
        fixture.screenshots.take_screen(None, &fixture.folder()).unwrap();
        let saved = fixture.saved();
        assert_eq!(saved.len(), 2, "two in one second get different names: {saved:?}");
        let first_pixels: Vec<u8> = saved.iter().map(|path| decode(&std::fs::read(path).unwrap()).2[0][0]).collect();
        assert!(first_pixels.contains(&b'H') && first_pixels.contains(&b'D'), "{first_pixels:?}");
        assert!(
            saved.iter().all(|path| !path.file_name().unwrap().to_str().unwrap().starts_with('.')),
            "no temp files"
        );
    }

    #[test]
    fn card_actions_only_reach_shots_novad_saved() {
        let fixture = Fixture::new("actions");
        fixture.screenshots.take_screen(Some("DP-1"), &fixture.folder()).unwrap();
        let id = fixture.events()[0]["data"]["id"].as_u64().unwrap();
        assert!(fixture.screenshots.act(id + 1, ScreenshotAction::Delete).is_err());
        fixture.screenshots.act(id, ScreenshotAction::Delete).unwrap();
        assert!(fixture.saved().is_empty());
        assert!(fixture.screenshots.act(id, ScreenshotAction::Open).is_err(), "deleted shots are forgotten");
    }

    #[test]
    fn a_failed_save_keeps_the_picker_and_a_failed_copy_still_saves() {
        let fixture = Fixture::new("failed-save");
        fixture.screenshots.pick_region(&outputs()).unwrap();
        let blocked = fixture.dir.join("blocked");
        std::fs::write(&blocked, "").unwrap();
        let picked = region("DP-1", 0, 0, 2, 2);
        assert!(fixture.screenshots.save_region(&picked, &blocked.join("Screenshots")).is_err());
        fixture.events();
        fixture.screenshots.save_region(&picked, &fixture.folder()).unwrap();
        let events = fixture.events();
        assert_eq!(events[0]["event"], "capture_ended", "only now: {events:?}");
        assert_eq!(events[1]["data"]["copied"], true);

        fake(&fixture.dir.join("bin"), WL_COPY, "exit 1");
        fixture.screenshots.take_screen(Some("DP-1"), &fixture.folder()).unwrap();
        let events = fixture.events();
        assert_eq!(events[0]["data"]["copied"], false, "{events:?}");
        assert_eq!(fixture.saved().len(), 2);
    }

    #[test]
    fn ppm_frames_are_read_and_odd_ones_refused() {
        let image = Image::from_ppm(&frame("DP-1")).unwrap();
        assert_eq!((image.width, image.height), (FRAME_WIDTH, FRAME_HEIGHT));
        assert_eq!(&image.rgb[..RGB], &[b'D', 0, 0]);
        let mut short = frame("DP-1");
        short.pop();
        assert!(Image::from_ppm(&short).err().unwrap().contains("cut short"));
        assert!(Image::from_ppm(b"P3\n1 1\n255\n0 0 0").is_err(), "ASCII PPM");
        assert!(Image::from_ppm(b"P6\n1 1\n65535\n\0\0\0\0\0\0").is_err(), "16-bit");
        assert!(Image::from_ppm(b"").is_err());
    }

    #[test]
    fn a_tool_that_hangs_is_stopped() {
        let fixture = Fixture::new("hang");
        let started = Instant::now();
        let error = fixture.screenshots.run("sleep", &["30".into()], None).unwrap_err();
        assert!(error.contains("didn't finish"), "{error}");
        assert!(started.elapsed() < TOOL_TIMEOUT * 2);
    }
}
