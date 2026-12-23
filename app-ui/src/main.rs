mod args;
mod demo;
mod memory;
mod process_name;
mod replay;

use args::Args;
use gpui::{App, QuitMode, SharedString, Subscription};
use gpui_platform::application;
use nova_daemon_info::SOCKET_VAR;
use nova_desktop_info::{Capability, Desktop, Output};
use nova_look::{IconAssets, Theme};
use nova_stage::{Stage, StageOptions};
use nova_ui_client::Daemon;
use nova_ui_client::fake::FakeDaemon;
use std::path::PathBuf;
use std::process::ExitCode;

struct GpuiErrors;

// GPUI names each window that lost its device, once; wgpu repeats the loss at every try:
// https://github.com/gfx-rs/wgpu/blob/wgpu-core-v31.0.1/wgpu-core/src/device/resource.rs#L5674
const DEVICE_LOST_LOG: &str = "wgpu_core::device::resource";
const DRAWN_AGAIN_LOG: &str = "gpui::gpu_recovery";

impl log::Log for GpuiErrors {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        match metadata.target() {
            DEVICE_LOST_LOG => false,
            DRAWN_AGAIN_LOG => true,
            _ => metadata.level() <= log::Level::Error,
        }
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            eprintln!("{} nova-ui: gpui: {}", record.level(), record.args());
        }
    }

    fn flush(&self) {}
}

fn main() -> ExitCode {
    memory::give_back_large_blocks();
    process_name::follow_command_line();
    if log::set_logger(&GpuiErrors).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }
    let args = match Args::parse(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(problem) => {
            eprintln!("nova-ui: {problem}\n\n{}", args::USAGE);
            return ExitCode::from(2);
        }
    };
    eprintln!("INFO nova-ui {} started", env!("CARGO_PKG_VERSION"));
    let (socket, _replayed) = match socket(&args) {
        Ok(found) => found,
        Err(problem) => {
            eprintln!("ERROR nova-ui: {problem}");
            return ExitCode::FAILURE;
        }
    };
    let quits_by_itself = args.demo_toggles.is_some();
    application().with_assets(IconAssets).run(move |cx: &mut App| {
        // GPUI quits a Linux program when its last window closes, as every window does when the last screen goes:
        // https://linear.app/imperaluna/issue/IMP-403
        cx.set_quit_mode(QuitMode::Explicit);
        Daemon::connect(socket, cx);
        for followed in follow_novad(cx) {
            followed.detach();
        }
        register_features(cx);
        let extra_slots = if args.demo { demo::slots(cx) } else { Vec::new() };
        Stage::start(StageOptions { extra_slots, log_frames: args.frames }, cx);
        if let Some(times) = args.demo_toggles {
            let panel = args.demo_panel.unwrap_or_else(|| demo::CENTER_PANEL.into());
            demo::toggle_by_itself(panel, times, cx);
        }
    });
    if quits_by_itself {
        return ExitCode::SUCCESS;
    }
    eprintln!("ERROR nova-ui: GPUI's event loop stopped, most likely because the compositor closed the connection");
    ExitCode::FAILURE
}

fn register_features(cx: &mut App) {
    nova_ai_usage_ui::register(cx);
    nova_bar_ui::register(cx);
    nova_bluetooth_ui::register(cx);
    nova_clock_ui::register(cx);
    nova_keep_awake_ui::register(cx);
    nova_launcher_ui::register(cx);
    nova_lock_ui::register(cx);
    nova_media_ui::register(cx);
    nova_microphone_ui::register(cx);
    nova_network_ui::register(cx);
    nova_notes_ui::register(cx);
    nova_notifications_ui::register(cx);
    nova_peripherals_ui::register(cx);
    nova_power_ui::register(cx);
    nova_quick_settings_ui::register(cx);
    nova_resources_ui::register(cx);
    nova_screenshot_ui::register(cx);
    nova_sound_ui::register(cx);
    nova_tray_ui::register(cx);
    nova_volume_osd_ui::register(cx);
    nova_wallpaper_ui::register(cx);
    nova_workspaces_ui::register(cx);
}

fn follow_novad(cx: &mut App) -> [Subscription; 3] {
    let theme = Daemon::on_event(nova_theme_info::TOPIC, cx, |nova_theme_info::Event::Theme(theme), cx| {
        Theme::set(Theme::from(&theme), cx);
    });
    let toggle = Daemon::on_event(nova_bar_api::TOPIC, cx, |nova_bar_api::Event::Toggle { panel, output }, cx| {
        Stage::toggle_on_output(panel.name(), output.as_deref(), cx);
    });
    let fullscreen =
        Daemon::on_event(nova_desktop_info::TOPIC, cx, |nova_desktop_info::Event::Compositor(desktop), cx| {
            Stage::set_fullscreen(fullscreen_outputs(&desktop), cx);
            Stage::follow_desktop(&desktop, cx);
        });
    [theme, toggle, fullscreen]
}

fn fullscreen_outputs(desktop: &Desktop) -> Vec<SharedString> {
    if !desktop.capabilities.contains(&Capability::Fullscreen) {
        return Vec::new();
    }
    let shows_fullscreen = |output: &&Output| output.workspaces.iter().any(|each| each.active && each.fullscreen);
    desktop.outputs.iter().filter(shows_fullscreen).map(|output| output.name.clone().into()).collect()
}

fn socket(args: &Args) -> Result<(PathBuf, Option<FakeDaemon>), String> {
    if let Some((socket, novad)) = replay::start(&args.replay)? {
        return Ok((socket, Some(novad)));
    }
    match std::env::var_os(SOCKET_VAR) {
        Some(socket) => Ok((socket.into(), None)),
        None => Err(format!(
            "{SOCKET_VAR} isn't set. novad sets it when it starts nova-ui; by hand, set it to novad's socket \
             or pass --replay."
        )),
    }
}
