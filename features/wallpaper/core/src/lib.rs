mod config;
mod drawing;
pub mod folder;
mod source;

pub use config::WallpaperConfig;
use nova_base::backoff::{Backoff, Restarts};
use nova_base::{lock, state_file};
use nova_log::Logger;
use nova_modules::not_ready;
use nova_process::child;
use nova_wallpaper_api::Wallpapers;
use serde::{Deserialize, Serialize};
use source::{Problem, Source};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use drawing::*;

pub const FEATURE_ID: &str = "wallpaper";
const LOG_SOURCE: &str = "wallpaper";
const DAEMON: &str = "awww-daemon";
const CLIENT: &str = "awww";
const NAMESPACE: &str = "nova";
const TRANSITION: &str = "fade";
const TRANSITION_SECONDS: &str = "1";
const TRANSITION_FPS: &str = "120";
const RESIZE: &str = "crop";
const STATE_FILE: &str = "wallpaper.json";
const READY_TIMEOUT: Duration = Duration::from_secs(5);
const READY_POLL: Duration = Duration::from_millis(50);
const QUERY_TIMEOUT: Duration = Duration::from_secs(1);
const IMAGE_TIMEOUT: Duration = Duration::from_secs(30);
const FIRST_RESEND: Duration = Duration::from_secs(1);
const MAX_RESEND: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "T: Deserialize<'de>"))]
struct Choice<T = Source> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    path: Option<T>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    outputs: BTreeMap<String, T>,
}

impl<T> Default for Choice<T> {
    fn default() -> Self {
        Self { path: None, outputs: BTreeMap::new() }
    }
}

impl<T: Clone> Choice<T> {
    fn is_empty(&self) -> bool {
        self.path.is_none() && self.outputs.is_empty()
    }

    fn per_output(&self, names: &[String]) -> BTreeMap<String, T> {
        names
            .iter()
            .filter_map(|name| Some((name.clone(), self.outputs.get(name).or(self.path.as_ref())?.clone())))
            .collect()
    }

    fn all(&self) -> impl Iterator<Item = &T> {
        self.path.iter().chain(self.outputs.values())
    }
}

impl Choice {
    fn from_config(config: &WallpaperConfig, logger: &Logger) -> Self {
        let resolve = |setting: String, text: &str| {
            Source::from_config(&setting, text)
                .map_err(|e| logger.warn(LOG_SOURCE, &format!("{e}, ignoring it")))
                .ok()
                .filter(|source| can_be_shown(source, logger))
        };
        Self {
            path: config.path.as_deref().and_then(|path| resolve("[wallpaper] path".into(), path)),
            outputs: config
                .outputs
                .iter()
                .filter_map(|(name, path)| Some((name.clone(), resolve(format!("[wallpaper.outputs] {name}"), path)?)))
                .collect(),
        }
    }

    fn only_images_over(&self, configured: &Self, logger: &Logger) -> Self {
        let path = self.path.clone().filter(|path| can_be_shown(path, logger));
        let mut choice = match path {
            Some(path) => Self { path: Some(path), outputs: BTreeMap::new() },
            None => configured.clone(),
        };
        let own = self.outputs.iter().filter(|(_, source)| can_be_shown(source, logger));
        choice.outputs.extend(own.map(|(name, source)| (name.clone(), source.clone())));
        choice
    }

    fn wire(&self) -> Wallpapers {
        Wallpapers {
            path: self.path.as_ref().map(Source::to_string),
            outputs: self.outputs.iter().map(|(name, source)| (name.clone(), source.to_string())).collect(),
        }
    }
}

fn can_be_shown(source: &Source, logger: &Logger) -> bool {
    match source.image() {
        Err(problem @ Problem::NotAnImage(_)) => {
            logger.warn(LOG_SOURCE, &format!("{problem}, ignoring it"));
            false
        }
        Ok(_) | Err(Problem::Unreadable(_)) => true,
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    config: WallpaperConfig,
    choice: Choice,
}

#[derive(Debug, Clone, PartialEq)]
enum Outputs {
    Known(Vec<String>),
    Unknown,
    Unfollowed,
}

#[derive(Clone, Copy)]
struct Drive<'a> {
    path_var: &'a str,
    logger: &'a Arc<Logger>,
    stopped: &'a dyn Fn() -> bool,
}

pub struct Wallpaper {
    shared: Arc<Shared>,
    state_file: PathBuf,
    logger: Arc<Logger>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

struct State {
    ready: bool,
    config: Option<WallpaperConfig>,
    from_config: Choice,
    chosen: Option<Choice>,
    outputs: Outputs,
    stale: BTreeSet<String>,
    all_stale: bool,
    daemon: Running,
    changed: bool,
    stopped: bool,
}

impl State {
    fn current(&self) -> &Choice {
        self.chosen.as_ref().unwrap_or(&self.from_config)
    }
}

#[derive(Default)]
struct Running {
    pid: Option<u32>,
    ending: bool,
    crashed: bool,
}

impl Running {
    fn end(&mut self) {
        if let Some(pid) = self.pid.filter(|_| !self.ending) {
            self.ending = true;
            child::end(pid);
        }
    }
}

impl Wallpaper {
    pub fn start(state_dir: &Path, path_var: String, follows_compositor: bool, logger: Arc<Logger>) -> Arc<Self> {
        let state = State {
            ready: false,
            config: None,
            from_config: Choice::default(),
            chosen: None,
            outputs: if follows_compositor { Outputs::Unknown } else { Outputs::Unfollowed },
            stale: BTreeSet::new(),
            all_stale: false,
            daemon: Running::default(),
            changed: false,
            stopped: false,
        };
        let shared = Arc::new(Shared { state: Mutex::new(state), wake: Condvar::new() });
        let (running, thread_logger) = (Arc::clone(&shared), Arc::clone(&logger));
        std::thread::spawn(move || running.run(&path_var, &thread_logger));
        Arc::new(Self { shared, state_file: state_dir.join(STATE_FILE), logger })
    }

    pub fn configure(&self, ready: bool, config: &WallpaperConfig) {
        let config = &config.images();
        let mut state = lock(&self.shared.state);
        if state.config.as_ref() != Some(config) {
            let first = state.config.is_none();
            state.from_config = Choice::from_config(config, &self.logger);
            state.chosen = match first {
                true => self.saved_over(config, &state.from_config),
                false => None,
            };
            if state.chosen.is_none() {
                self.forget_saved();
            }
            state.config = Some(config.clone());
        }
        state.ready = ready;
        self.changed(state);
    }

    pub fn outputs(&self, names: Vec<String>) {
        let mut state = lock(&self.shared.state);
        if let Outputs::Known(before) = &state.outputs {
            let gone: Vec<String> = before.iter().filter(|name| !names.contains(name)).cloned().collect();
            state.stale.extend(gone);
        }
        let outputs = Outputs::Known(names);
        if state.outputs != outputs {
            state.outputs = outputs;
            self.changed(state);
        }
    }

    pub fn set(&self, path: &str, output: Option<&str>) -> Result<(), String> {
        self.current()?;
        let source = Source::from_request(path)?;
        source.image().map_err(|problem| problem.to_string())?;
        let mut state = lock(&self.shared.state);
        if !state.ready {
            return Err(not_ready(FEATURE_ID));
        }
        let mut choice = state.current().clone();
        match output {
            Some(name) => {
                check_output(name, &state.outputs)?;
                choice.outputs.insert(name.to_owned(), source);
            }
            None => choice = Choice { path: Some(source), outputs: BTreeMap::new() },
        }
        let stale = output.map(str::to_owned);
        let saved = Saved { config: state.config.clone().unwrap_or_default(), choice };
        state_file::save(&self.state_file, &saved)
            .map_err(|e| format!("can't save the choice to {}: {e}", self.state_file.display()))?;
        state.chosen = Some(saved.choice);
        match stale {
            Some(name) => _ = state.stale.insert(name),
            None => state.all_stale = true,
        }
        self.changed(state);
        Ok(())
    }

    pub fn current(&self) -> Result<Wallpapers, String> {
        let state = lock(&self.shared.state);
        match state.ready {
            true => Ok(state.current().wire()),
            false => Err(not_ready(FEATURE_ID)),
        }
    }

    pub fn stop(&self) {
        let mut state = lock(&self.shared.state);
        state.stopped = true;
        state.daemon.end();
        self.changed(state);
    }

    fn changed(&self, mut state: MutexGuard<'_, State>) {
        state.changed = true;
        self.shared.wake.notify_all();
    }

    fn saved_over(&self, config: &WallpaperConfig, configured: &Choice) -> Option<Choice> {
        let text = match std::fs::read_to_string(&self.state_file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                self.logger.warn(LOG_SOURCE, &format!("can't read {}: {e}", self.state_file.display()));
                return None;
            }
        };
        match serde_json::from_str::<Saved>(&text) {
            Ok(saved) if saved.config == *config => self.only_images(saved, configured),
            Ok(_) => {
                self.logger.info(LOG_SOURCE, "[wallpaper] changed since `nova wallpaper` was used, so it wins");
                None
            }
            Err(e) => {
                self.logger.warn(LOG_SOURCE, &format!("ignoring {}: {e}", self.state_file.display()));
                None
            }
        }
    }

    fn only_images(&self, saved: Saved, configured: &Choice) -> Option<Choice> {
        let choice = saved.choice.only_images_over(configured, &self.logger);
        if choice == saved.choice {
            return Some(choice);
        }
        if choice == *configured {
            return None;
        }
        let saved = Saved { choice, ..saved };
        if let Err(e) = state_file::save(&self.state_file, &saved) {
            self.logger.warn(LOG_SOURCE, &format!("can't save the choice to {}: {e}", self.state_file.display()));
        }
        Some(saved.choice)
    }

    fn forget_saved(&self) {
        match std::fs::remove_file(&self.state_file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                self.logger.warn(LOG_SOURCE, &format!("can't remove {}: {e}", self.state_file.display()));
            }
            _ => {}
        }
    }
}

fn check_output(name: &str, outputs: &Outputs) -> Result<(), String> {
    if name.is_empty() || name.contains(',') {
        return Err(format!("{name:?} isn't an output name"));
    }
    match outputs {
        Outputs::Known(names) if !names.iter().any(|known| known == name) => {
            Err(format!("there's no output {name:?} (there's {})", names.join(", ")))
        }
        _ => Ok(()),
    }
}

impl Shared {
    fn run(self: &Arc<Self>, path_var: &str, logger: &Arc<Logger>) {
        let mut awww = Awww {
            shown: Shown::default(),
            restarts: Restarts::default(),
            start_at: None,
            resend: Backoff::new(FIRST_RESEND, MAX_RESEND),
            resend_at: None,
        };
        let stopped = || lock(&self.state).stopped;
        let drive = Drive { path_var, logger, stopped: &stopped };
        loop {
            let mut state = lock(&self.state);
            let idle = |state: &mut State| !state.stopped && !state.changed && !state.daemon.crashed;
            state = match [awww.start_at, awww.resend_at].into_iter().flatten().min() {
                None => self.wake.wait_while(state, idle).unwrap_or_else(|e| e.into_inner()),
                Some(due) => {
                    let wait = due.saturating_duration_since(Instant::now());
                    self.wake.wait_timeout_while(state, wait, idle).unwrap_or_else(|e| e.into_inner()).0
                }
            };
            if state.stopped {
                return;
            }
            if std::mem::take(&mut state.daemon.crashed) {
                awww.shown = Shown::default();
                let wait = awww.restarts.after_exit();
                logger.warn(LOG_SOURCE, &format!("{DAEMON} ended, starting it again in {}s", wait.as_secs()));
                awww.start_at = Some(Instant::now() + wait);
            }
            if std::mem::take(&mut state.all_stale) {
                awww.shown = Shown::default();
            }
            for name in std::mem::take(&mut state.stale) {
                awww.shown.outputs.remove(&name);
                awww.shown.unfollowed = None;
            }
            state.changed = false;
            let choice = if state.ready { state.current().clone() } else { Choice::default() };
            let outputs = state.outputs.clone();
            drop(state);
            self.drive_awww(&images(&choice, &outputs, logger), &outputs, &mut awww, drive);
        }
    }

    fn drive_awww(self: &Arc<Self>, images: &Choice<PathBuf>, outputs: &Outputs, awww: &mut Awww, drive: Drive) {
        let Drive { path_var, logger, .. } = drive;
        let mut state = lock(&self.state);
        if state.stopped {
            return;
        }
        if images.is_empty() {
            if state.daemon.pid.is_some() {
                logger.info(LOG_SOURCE, &format!("no image to show, stopping {DAEMON}"));
                state.daemon.end();
            }
            (awww.start_at, awww.resend_at) = (None, None);
            return;
        }
        if state.daemon.pid.is_none() {
            if awww.start_at.is_some_and(|at| at > Instant::now()) {
                awww.resend_at = None;
                return;
            }
            awww.start_at = None;
            awww.shown = Shown::default();
            awww.restarts.started();
            if let Err(e) = self.start_daemon(&mut state, path_var, logger) {
                logger.warn(LOG_SOURCE, &format!("can't start {DAEMON}: {e}"));
                awww.start_at = Some(Instant::now() + awww.restarts.after_exit());
                return;
            }
            drop(state);
            if let Err(e) = self.wait_ready(path_var) {
                logger.warn(LOG_SOURCE, &format!("{DAEMON} didn't start answering: {e}"));
                if let Some(pid) = lock(&self.state).daemon.pid {
                    child::end(pid);
                }
                return;
            }
        } else {
            drop(state);
        }
        if show(images, outputs, &mut awww.shown, drive) {
            awww.resend.reset();
            awww.resend_at = None;
        } else {
            awww.resend_at = Some(Instant::now() + awww.resend.next());
        }
    }

    fn start_daemon(self: &Arc<Self>, state: &mut State, path_var: &str, logger: &Arc<Logger>) -> std::io::Result<()> {
        let mut command = Command::new(DAEMON);
        command.args(["--namespace", NAMESPACE, "--no-cache", "--quiet"]).env("PATH", path_var);
        let shared = Arc::clone(self);
        let exit_logger = Arc::clone(logger);
        let pid = child::watch(&mut command, move |gone| {
            let mut state = lock(&shared.state);
            state.daemon.pid = None;
            let asked = std::mem::take(&mut state.daemon.ending);
            state.daemon.crashed = !asked;
            state.changed |= asked;
            exit_logger.info(LOG_SOURCE, &format!("{DAEMON} exited ({})", gone.reap()));
            shared.wake.notify_all();
        })?;
        state.daemon.pid = Some(pid);
        logger.info(LOG_SOURCE, &format!("started {DAEMON} (pid {pid})"));
        Ok(())
    }

    fn wait_ready(&self, path_var: &str) -> Result<(), String> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            if lock(&self.state).stopped {
                return Err("novad is stopping".into());
            }
            let problem = match query(path_var) {
                Ok(output) if output.status.success() => return Ok(()),
                Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
                Err(e) => e.to_string(),
            };
            if lock(&self.state).daemon.pid.is_none() {
                return Err("it exited".into());
            }
            if Instant::now() >= deadline {
                return Err(problem);
            }
            nova_base::backoff::wait_out(READY_POLL);
        }
    }
}

#[cfg(test)]
mod tests;
