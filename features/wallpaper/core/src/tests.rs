use super::*;
use nova_carrier::log::LogLevel;
use nova_hub::Hub;
use nova_test_support::{TempDir, eventually, wait_until};

const WAIT: Duration = Duration::from_secs(10);
const OLD_WORKSHOP_ID: &str = "2861349227";

struct Fixture {
    dir: TempDir,
    logger: Arc<Logger>,
    path: String,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = TempDir::new(&format!("wallpaper-{name}"));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let runs = dir.join("runs");
        nova_test_support::write_program(
            &dir.join("bin"),
            DAEMON,
            &format!("echo $$ >> '{}'\nexec sleep 30", runs.display()),
        );
        nova_test_support::write_program(
            &dir.join("bin"),
            CLIENT,
            &format!(
                "[ \"$1\" = img ] && [ -e '{}' ] && exit 1\necho \"$*\" >> '{}'\nexit 0",
                dir.join("fail").display(),
                dir.join("awww").display(),
            ),
        );
        for image in [dir.join("dusk.png"), dir.join("tide.png")] {
            let file = std::fs::File::create(image).unwrap();
            let mut encoder = png::Encoder::new(file, 1, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.write_header().unwrap().write_image_data(&[0, 0, 0]).unwrap();
        }
        std::fs::write(dir.join("rain.webm"), "frames").unwrap();
        let logger =
            Arc::new(Logger::open(&dir.join("logs"), LogLevel::Debug, false, Arc::new(Hub::default())).unwrap());
        let path = nova_test_support::fake_path(&dir.join("bin"), &["sleep"]);
        Self { dir, logger, path }
    }

    fn start(&self) -> Arc<Wallpaper> {
        Wallpaper::start(&self.dir.join("state"), self.path.clone(), true, Arc::clone(&self.logger))
    }

    fn image(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }

    fn config(&self, name: &str) -> WallpaperConfig {
        WallpaperConfig { path: Some(self.image(name)), ..WallpaperConfig::default() }
    }

    fn runs(&self, count: usize) -> Vec<i32> {
        eventually(WAIT, &format!("{DAEMON} to start {count} times"), || {
            let runs: Vec<i32> = std::fs::read_to_string(self.dir.join("runs"))
                .unwrap_or_default()
                .lines()
                .map(|line| line.parse().unwrap())
                .collect();
            (runs.len() >= count).then_some(runs)
        })
    }

    fn images(&self, count: usize) -> Vec<(String, String)> {
        eventually(WAIT, &format!("{count} images sent"), || {
            let sent = self.sent();
            (sent.len() >= count).then_some(sent)
        })
    }

    fn shows(&self, expected: &[(&str, &str)]) {
        wait_until(WAIT, &format!("outputs to show {expected:?}"), || {
            let sent = self.sent();
            let last: BTreeMap<&str, &str> = sent
                .iter()
                .flat_map(|(outputs, image)| outputs.split(',').map(move |output| (output, image.as_str())))
                .collect();
            expected.iter().all(|(output, image)| last.get(*output) == Some(image))
        });
    }

    fn sent(&self) -> Vec<(String, String)> {
        std::fs::read_to_string(self.dir.join("awww"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("img "))
            .map(|line| {
                let words: Vec<&str> = line.split(' ').collect();
                let outputs = words.iter().position(|word| *word == "--outputs").map(|at| words[at + 1]);
                (outputs.unwrap_or("every").to_owned(), words.last().unwrap().to_string())
            })
            .collect()
    }

    fn save(&self, config: &WallpaperConfig, choice: &serde_json::Value) {
        let saved = serde_json::json!({ "config": config, "choice": choice });
        std::fs::create_dir_all(self.dir.join("state")).unwrap();
        std::fs::write(self.dir.join("state").join(STATE_FILE), saved.to_string()).unwrap();
    }

    fn start_on(&self, names: &[&str], config: &WallpaperConfig) -> Arc<Wallpaper> {
        let wallpaper = self.start();
        wallpaper.outputs(outputs(names));
        wallpaper.configure(true, config);
        wallpaper
    }

    fn times_ignored(&self) -> usize {
        let log = std::fs::read_to_string(nova_paths::log_file(&self.dir.join("logs"))).unwrap_or_default();
        log.lines().filter(|line| line.contains("only images") && line.contains("ignoring it")).count()
    }
}

fn alive(pid: i32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
        && !std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default().contains(") Z ")
}

fn outputs(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn nothing_runs_until_an_image_is_set() {
    let fixture = Fixture::new("unset");
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1", "DP-2"]));
    wallpaper.configure(true, &WallpaperConfig::default());
    nova_test_support::settle(Duration::from_millis(300));
    assert!(!fixture.dir.join("runs").exists(), "a wallpaper tool of the user's keeps the screen");
    wallpaper.set(&fixture.image("dusk.png"), None).unwrap();
    fixture.runs(1);
    assert_eq!(fixture.images(1), [("DP-1,DP-2".into(), fixture.image("dusk.png"))]);
    let line = std::fs::read_to_string(fixture.dir.join("awww")).unwrap();
    assert!(line.contains("--namespace nova") && line.contains("--transition-type fade"), "{line}");
    wallpaper.stop();
}

#[test]
fn only_outputs_that_change_get_an_image() {
    let fixture = Fixture::new("changes");
    let wallpaper = fixture.start();
    wallpaper.configure(true, &fixture.config("dusk.png"));
    nova_test_support::settle(Duration::from_millis(300));
    assert!(fixture.sent().is_empty(), "nothing before the outputs are known");
    wallpaper.outputs(outputs(&["DP-1", "DP-2"]));
    let (dusk, tide) = (fixture.image("dusk.png"), fixture.image("tide.png"));
    assert_eq!(fixture.images(1), [("DP-1,DP-2".into(), dusk.clone())], "one fade for both");
    wallpaper.set(&tide, Some("DP-2")).unwrap();
    fixture.shows(&[("DP-1", &dusk), ("DP-2", &tide)]);
    wallpaper.outputs(outputs(&["DP-1", "DP-2", "HDMI-A-1"]));
    fixture.shows(&[("DP-1", &dusk), ("DP-2", &tide), ("HDMI-A-1", &dusk)]);
    let sent = fixture.sent().len();
    wallpaper.outputs(outputs(&["DP-1", "DP-2"]));
    wallpaper.outputs(outputs(&["DP-1", "DP-2", "HDMI-A-1"]));
    wait_until(WAIT, "HDMI-A-1 to get its image again", || {
        fixture.sent()[sent..]
            .iter()
            .any(|(again, image)| again.split(',').any(|output| output == "HDMI-A-1") && *image == dusk)
    });
    assert_eq!(wallpaper.current().unwrap().outputs["DP-2"], tide);
    assert_eq!(fixture.runs(1).len(), 1);
    wallpaper.stop();
}

#[test]
fn the_choice_lasts_until_the_config_changes() {
    let fixture = Fixture::new("saved");
    let config = fixture.config("dusk.png");
    let first = fixture.start();
    first.configure(true, &config);
    first.set(&fixture.image("tide.png"), None).unwrap();
    first.stop();
    let again = fixture.start();
    again.configure(true, &config);
    assert_eq!(again.current().unwrap().path, Some(fixture.image("tide.png")));
    let edited = WallpaperConfig { outputs: [("DP-2".into(), fixture.image("tide.png"))].into(), ..config };
    again.configure(true, &edited);
    assert_eq!(again.current().unwrap().path, Some(fixture.image("dusk.png")));
    assert!(!fixture.dir.join("state").join(STATE_FILE).exists());
    again.stop();
    let last = fixture.start();
    last.configure(true, &edited);
    assert_eq!(last.current().unwrap().path, Some(fixture.image("dusk.png")));
    last.stop();
}

#[test]
fn a_new_folder_keeps_the_choice() {
    let fixture = Fixture::new("folder");
    let config = fixture.config("dusk.png");
    let first = fixture.start();
    first.configure(true, &config);
    first.set(&fixture.image("tide.png"), None).unwrap();
    let moved = WallpaperConfig { folder: Some("/art".into()), ..config };
    first.configure(true, &moved);
    assert_eq!(first.current().unwrap().path, Some(fixture.image("tide.png")));
    first.stop();
    let again = fixture.start();
    again.configure(true, &moved);
    assert_eq!(again.current().unwrap().path, Some(fixture.image("tide.png")));
    again.stop();
}

#[test]
fn the_config_changing_while_novad_is_off_wins() {
    let fixture = Fixture::new("offline-edit");
    let first = fixture.start();
    first.configure(true, &fixture.config("dusk.png"));
    first.set(&fixture.image("tide.png"), None).unwrap();
    first.stop();
    let again = fixture.start();
    again.configure(true, &WallpaperConfig::default());
    assert_eq!(again.current(), Ok(Wallpapers::default()));
    again.stop();
}

#[test]
fn choosing_the_same_file_again_sends_it_again() {
    let fixture = Fixture::new("again");
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1", "DP-2"]));
    wallpaper.configure(true, &WallpaperConfig::default());
    let tide = fixture.image("tide.png");
    wallpaper.set(&tide, Some("DP-2")).unwrap();
    fixture.images(1);
    wallpaper.set(&tide, Some("DP-2")).unwrap();
    assert_eq!(fixture.images(2)[1], ("DP-2".into(), tide.clone()));
    wallpaper.set(&tide, None).unwrap();
    assert_eq!(fixture.images(3)[2], ("DP-1,DP-2".into(), tide));
    wallpaper.stop();
}

#[test]
fn a_failed_image_is_sent_again() {
    let fixture = Fixture::new("resend");
    std::fs::write(fixture.dir.join("fail"), "").unwrap();
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1"]));
    wallpaper.configure(true, &fixture.config("dusk.png"));
    fixture.runs(1);
    nova_test_support::settle(Duration::from_millis(300));
    std::fs::remove_file(fixture.dir.join("fail")).unwrap();
    fixture.shows(&[("DP-1", &fixture.image("dusk.png"))]);
    assert_eq!(fixture.runs(1).len(), 1, "the daemon is fine");
    wallpaper.stop();
}

#[test]
fn a_crashed_daemon_starts_again_and_gets_its_images_back() {
    let fixture = Fixture::new("crash");
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1"]));
    wallpaper.configure(true, &fixture.config("dusk.png"));
    let first = fixture.runs(1)[0];
    fixture.images(1);
    // SAFETY: kill only sends a signal.
    unsafe { libc::kill(first, libc::SIGKILL) };
    let second = fixture.runs(2)[1];
    assert_ne!(first, second);
    assert_eq!(fixture.images(2)[1], ("DP-1".into(), fixture.image("dusk.png")));
    wallpaper.stop();
    wait_until(WAIT, "stopping to end it", || !alive(second));
}

#[test]
fn the_daemon_stops_with_the_feature() {
    let fixture = Fixture::new("off");
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1"]));
    wallpaper.configure(true, &fixture.config("dusk.png"));
    let pid = fixture.runs(1)[0];
    wallpaper.configure(false, &fixture.config("dusk.png"));
    wait_until(WAIT, "the daemon to stop", || !alive(pid));
    assert!(wallpaper.set(&fixture.image("tide.png"), None).unwrap_err().contains("isn't ready"));
    nova_test_support::settle(Restarts::FIRST + Duration::from_millis(200));
    assert_eq!(fixture.runs(1).len(), 1, "not started again while off");
    wallpaper.stop();
}

#[test]
fn a_bad_choice_is_refused_and_changes_nothing() {
    let fixture = Fixture::new("refused");
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1", "DP-2"]));
    wallpaper.configure(true, &fixture.config("dusk.png"));
    assert!(wallpaper.set("dusk.png", None).unwrap_err().contains("absolute"));
    assert!(wallpaper.set(&fixture.image("missing.jpg"), None).unwrap_err().contains("can't read"));
    for not_an_image in [fixture.dir.display().to_string(), fixture.image("rain.webm")] {
        let refused = wallpaper.set(&not_an_image, None).unwrap_err();
        assert!(refused.contains("only images"), "{refused}");
    }
    let unknown = wallpaper.set(&fixture.image("tide.png"), Some("HDMI-A-1")).unwrap_err();
    assert!(unknown.contains("DP-1, DP-2"), "{unknown}");
    assert!(wallpaper.set(&fixture.image("tide.png"), Some("DP-1,DP-2")).is_err());
    assert_eq!(wallpaper.current().unwrap().path, Some(fixture.image("dusk.png")));
    assert!(!fixture.dir.join("state").join(STATE_FILE).exists());
    wallpaper.stop();
}

#[test]
fn images_come_back_after_awww_was_ended() {
    let fixture = Fixture::new("ended");
    let wallpaper = fixture.start();
    wallpaper.outputs(outputs(&["DP-1"]));
    let dusk = fixture.config("dusk.png");
    wallpaper.configure(true, &dusk);
    let first = fixture.runs(1)[0];
    fixture.images(1);
    wallpaper.configure(false, &dusk);
    wait_until(WAIT, "the daemon to end", || !alive(first));
    wallpaper.configure(true, &dusk);
    fixture.runs(2);
    assert_eq!(fixture.images(2)[1], ("DP-1".into(), fixture.image("dusk.png")));
    wallpaper.stop();
}

#[test]
fn an_old_saved_video_or_project_makes_way_for_the_configured_image() {
    for name in ["rain.webm", "bin", OLD_WORKSHOP_ID] {
        let fixture = Fixture::new(&format!("old-saved-{name}"));
        let old = if name == OLD_WORKSHOP_ID { name.to_owned() } else { fixture.image(name) };
        let config = fixture.config("dusk.png");
        fixture.save(&config, &serde_json::json!({ "path": old }));
        for _ in 0..2 {
            let wallpaper = fixture.start_on(&["DP-1"], &config);
            assert_eq!(wallpaper.current().unwrap().path, Some(fixture.image("dusk.png")), "{old}");
            fixture.shows(&[("DP-1", &fixture.image("dusk.png"))]);
            wallpaper.stop();
            assert!(!fixture.dir.join("state").join(STATE_FILE).exists(), "{old}");
            assert_eq!(fixture.times_ignored(), 1, "{old} is named once, not on each start");
        }
    }
}

#[test]
fn an_old_saved_choice_keeps_its_images() {
    let fixture = Fixture::new("old-saved-outputs");
    let (dusk, tide, rain) = (fixture.image("dusk.png"), fixture.image("tide.png"), fixture.image("rain.webm"));
    let config = WallpaperConfig { outputs: [("DP-2".into(), dusk.clone())].into(), ..Default::default() };
    fixture.save(&config, &serde_json::json!({ "path": rain, "outputs": { "DP-1": tide, "DP-3": OLD_WORKSHOP_ID } }));
    let kept =
        Wallpapers { path: None, outputs: [("DP-1".into(), tide.clone()), ("DP-2".into(), dusk.clone())].into() };
    for _ in 0..2 {
        let wallpaper = fixture.start_on(&["DP-1", "DP-2", "DP-3"], &config);
        assert_eq!(wallpaper.current(), Ok(kept.clone()));
        fixture.shows(&[("DP-1", &tide), ("DP-2", &dusk)]);
        wallpaper.stop();
        assert_eq!(fixture.times_ignored(), 2);
    }
    assert!(fixture.sent().iter().all(|(names, _)| !names.contains("DP-3")));
}

#[test]
fn an_old_configured_video_shows_nothing_and_is_named_once() {
    let fixture = Fixture::new("old-config");
    let outputs_of = [("DP-2".into(), fixture.image("tide.png")), ("DP-3".into(), OLD_WORKSHOP_ID.into())].into();
    let config = WallpaperConfig { path: Some(fixture.image("rain.webm")), outputs: outputs_of, ..Default::default() };
    let wallpaper = fixture.start_on(&["DP-1", "DP-2"], &config);
    fixture.shows(&[("DP-2", &fixture.image("tide.png"))]);
    wallpaper.outputs(outputs(&["DP-1", "DP-2", "DP-3"]));
    wallpaper.set(&fixture.image("dusk.png"), Some("DP-3")).unwrap();
    fixture.shows(&[("DP-3", &fixture.image("dusk.png"))]);
    assert_eq!(wallpaper.current().unwrap().path, None);
    assert_eq!(fixture.times_ignored(), 1);
    assert!(fixture.sent().iter().all(|(names, _)| !names.contains("DP-1")));
    wallpaper.stop();
}
