use crate::Problem;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1,
    zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
    zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

const NAMES_ITSELF: u32 = 4;
const LISTS_MODIFIERS: u32 = 3;
const NAMES_ITS_DEVICE: u32 = 4;
const OFFERS_GRAPHICS_MEMORY: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub format: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Default)]
pub struct Told {
    listed: bool,
    outputs: Vec<(WlOutput, String)>,
    pub modifiers: Vec<(u32, u64)>,
    pub device: Option<u64>,
    pub offer: Option<Offer>,
    pub offered: bool,
    pub ready: bool,
    failed: bool,
}

pub struct Session {
    queue: EventQueue<Told>,
    pub told: Told,
    pub handle: QueueHandle<Told>,
    pub screens: ZwlrScreencopyManagerV1,
    pub memory: ZwpLinuxDmabufV1,
    until: Instant,
}

fn bind<P: Proxy + 'static>(globals: &GlobalList, handle: &QueueHandle<Told>, version: u32) -> Result<P, Problem>
where
    Told: Dispatch<P, ()>,
{
    let missing = |_| Problem::Unsupported(format!("the compositor has no {} {version}", P::interface().name));
    globals.bind(handle, version..=version, ()).map_err(missing)
}

impl Session {
    pub fn open(patience: Duration) -> Result<Self, Problem> {
        let connection =
            Connection::connect_to_env().map_err(|error| Problem::failed("can't reach the compositor", error))?;
        let (globals, queue) = registry_queue_init::<Told>(&connection)
            .map_err(|error| Problem::failed("can't list what the compositor has", error))?;
        let handle = queue.handle();
        let screens = bind(&globals, &handle, OFFERS_GRAPHICS_MEMORY)?;
        let memory = bind(&globals, &handle, LISTS_MODIFIERS)?;
        if let Ok(told) = bind::<ZwpLinuxDmabufV1>(&globals, &handle, NAMES_ITS_DEVICE) {
            told.get_default_feedback(&handle, ());
        }
        for global in globals.contents().clone_list() {
            if global.interface == WlOutput::interface().name && global.version >= NAMES_ITSELF {
                globals.registry().bind::<WlOutput, _, _>(global.name, NAMES_ITSELF, &handle, ());
            }
        }
        let until = Instant::now() + patience;
        let mut session = Self { queue, told: Told::default(), handle, screens, memory, until };
        connection.display().sync(&session.handle, ());
        session.wait_for("list its screens", |told| told.listed)?;
        Ok(session)
    }

    pub fn output(&self, name: &str) -> Result<WlOutput, Problem> {
        let named = self.told.outputs.iter().find(|(_, known)| known == name);
        named.map(|(output, _)| output.clone()).ok_or_else(|| Problem::Failed(format!("the compositor has no {name}")))
    }

    pub fn wait_for(&mut self, what: &str, done: impl Fn(&Told) -> bool) -> Result<(), Problem> {
        let lost = |error: &dyn std::fmt::Display| Problem::failed("lost the compositor", error);
        loop {
            self.queue.dispatch_pending(&mut self.told).map_err(|error| lost(&error))?;
            if self.told.failed {
                return Err(Problem::Failed("the compositor refused the copy".into()));
            }
            if done(&self.told) {
                return Ok(());
            }
            self.queue.flush().map_err(|error| lost(&error))?;
            if let Some(read) = self.queue.prepare_read() {
                wait_readable(&read.connection_fd(), self.until, what)?;
                read.read().map_err(|error| lost(&error))?;
            }
        }
    }

    pub fn wait_drawn(&self, picture: impl AsFd) -> Result<(), Problem> {
        wait_readable(&picture, self.until, "finish drawing the copy")
    }
}

fn wait_readable(on: &impl AsFd, until: Instant, what: &str) -> Result<(), Problem> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let timeout = Timespec::try_from(left).map_err(|error| Problem::failed("can't wait that long", error))?;
        match poll(&mut [PollFd::new(on, PollFlags::IN)], Some(&timeout)) {
            Ok(0) => return Err(Problem::Failed(format!("the compositor took too long to {what}"))),
            Ok(_) => return Ok(()),
            Err(Errno::INTR) => {}
            Err(error) => return Err(Problem::failed("can't wait for the compositor", error)),
        }
    }
}

delegate_noop!(Told: ignore WlBuffer);
delegate_noop!(Told: ignore ZwpLinuxBufferParamsV1);
delegate_noop!(Told: ZwlrScreencopyManagerV1);

impl Dispatch<WlRegistry, GlobalListContents> for Told {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlCallback, ()> for Told {
    fn event(told: &mut Self, _: &WlCallback, _: wl_callback::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {
        told.listed = true;
    }
}

impl Dispatch<WlOutput, ()> for Told {
    fn event(
        told: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            told.outputs.push((output.clone(), name));
        }
    }
}

impl Dispatch<ZwpLinuxDmabufV1, ()> for Told {
    fn event(
        told: &mut Self,
        _: &ZwpLinuxDmabufV1,
        event: zwp_linux_dmabuf_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_dmabuf_v1::Event::Modifier { format, modifier_hi, modifier_lo } = event {
            told.modifiers.push((format, u64::from(modifier_hi) << u32::BITS | u64::from(modifier_lo)));
        }
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for Told {
    fn event(
        told: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_linux_dmabuf_feedback_v1::Event::MainDevice { device } = event {
            told.device = device.try_into().ok().map(u64::from_ne_bytes);
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for Told {
    fn event(
        told: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::LinuxDmabuf { format, width, height } => {
                told.offer = Some(Offer { format, width, height });
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => told.offered = true,
            zwlr_screencopy_frame_v1::Event::Ready { .. } => told.ready = true,
            zwlr_screencopy_frame_v1::Event::Failed => told.failed = true,
            _ => {}
        }
    }
}
