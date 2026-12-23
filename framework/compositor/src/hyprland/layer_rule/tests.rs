use super::super::{EVENTS_SOCKET, Hyprland, REQUEST_SOCKET};
use crate::{Compositor, recorded_dir};
use nova_base::lock;
use nova_carrier::log::LogLevel;
use nova_hub::Hub;
use nova_log::Logger;
use nova_test_support::{TempDir, wait_until};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const RULE: &str =
    r#"eval hl.layer_rule({ name = "nova-no-anim", match = { namespace = "^(nova-.*)$" }, no_anim = true })"#;
const NO_LUA: &str = "eval is only supported with the lua config manager";
const PATIENCE: Duration = Duration::from_secs(10);

struct FakeHyprland {
    dir: TempDir,
    requests: Arc<Mutex<Vec<String>>>,
    followers: Receiver<UnixStream>,
}

impl FakeHyprland {
    fn answering(name: &str, rule_answer: &'static str) -> Self {
        let dir = TempDir::new(name);
        let requests: Arc<Mutex<Vec<String>>> = Arc::default();
        let asked = Arc::clone(&requests);
        let socket = UnixListener::bind(dir.path().join(REQUEST_SOCKET)).unwrap();
        std::thread::spawn(move || {
            for stream in socket.incoming() {
                let mut stream = stream.unwrap();
                let mut request = String::new();
                stream.read_to_string(&mut request).unwrap();
                let answer = match request.strip_prefix("j/") {
                    Some(query) => {
                        std::fs::read_to_string(recorded_dir().join(format!("hyprland-0.57/{query}.json"))).unwrap()
                    }
                    None => rule_answer.to_owned(),
                };
                lock(&asked).push(request);
                stream.write_all(answer.as_bytes()).unwrap();
            }
        });
        let events = UnixListener::bind(dir.path().join(EVENTS_SOCKET)).unwrap();
        let (follow, followers) = channel();
        std::thread::spawn(move || events.incoming().try_for_each(|stream| follow.send(stream.unwrap())));
        Self { dir, requests, followers }
    }

    fn start(&self) -> (Arc<Compositor>, PathBuf) {
        let logs = self.dir.path().join("logs");
        let hub = Arc::new(Hub::default());
        let logger = Arc::new(Logger::open(&logs, LogLevel::Info, false, Arc::clone(&hub)).unwrap());
        let backend = Hyprland::new(self.dir.path().to_owned());
        (Compositor::start(Box::new(backend), hub, logger), logs)
    }

    fn rules_set(&self) -> usize {
        lock(&self.requests).iter().filter(|request| *request == RULE).count()
    }

    fn reload(&self, events: &mut UnixStream) {
        let before = self.rules_set();
        events.write_all(b"configreloaded>>\n").unwrap();
        wait_until(PATIENCE, "the rule set again", || self.rules_set() > before);
    }
}

fn logged(logs: &PathBuf) -> String {
    let files = std::fs::read_dir(logs).unwrap();
    files.map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap()).collect()
}

#[test]
fn the_rule_is_set_before_the_compositor_is_handed_over() {
    let hyprland = FakeHyprland::answering("layer-rule-start", "ok");
    let (_compositor, _) = hyprland.start();
    assert_eq!(lock(&hyprland.requests).first().map(String::as_str), Some(RULE));
}

#[test]
fn a_reload_sets_the_rule_again() {
    let hyprland = FakeHyprland::answering("layer-rule-reload", "ok");
    let (compositor, logs) = hyprland.start();
    let mut events = hyprland.followers.recv_timeout(PATIENCE).unwrap();
    wait_until(PATIENCE, "the desktop", || compositor.desktop().is_some());
    hyprland.reload(&mut events);
    hyprland.reload(&mut events);
    assert!(!logged(&logs).contains("refused"), "{}", logged(&logs));
}

#[test]
fn a_refusal_is_logged_once_and_the_desktop_still_shows() {
    let hyprland = FakeHyprland::answering("layer-rule-refused", NO_LUA);
    let (compositor, logs) = hyprland.start();
    let mut events = hyprland.followers.recv_timeout(PATIENCE).unwrap();
    wait_until(PATIENCE, "the desktop", || compositor.desktop().is_some());
    hyprland.reload(&mut events);
    hyprland.reload(&mut events);
    let log = logged(&logs);
    assert_eq!(log.matches(NO_LUA).count(), 1, "{log}");
    assert!(!log.contains("lost Hyprland"), "{log}");
}
