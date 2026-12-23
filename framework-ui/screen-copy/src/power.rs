use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::collections::HashMap;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    zwlr_output_power_v1::{self, Mode, ZwlrOutputPowerV1},
};

const NAMES_ITSELF: u32 = 4;
const FIRST_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Power {
    pub output: String,
    pub on: bool,
}

pub fn follow_power() -> std::io::Result<UnboundedReceiver<Power>> {
    let (changes, changed) = unbounded();
    std::thread::Builder::new().name("screen-power".into()).spawn(move || follow(changes))?;
    Ok(changed)
}

struct Follower {
    manager: ZwlrOutputPowerManagerV1,
    outputs: HashMap<u32, WlOutput>,
    changes: UnboundedSender<Power>,
}

fn follow(changes: UnboundedSender<Power>) {
    let Ok(connection) = Connection::connect_to_env() else { return };
    let Ok((globals, mut queue)) = registry_queue_init::<Follower>(&connection) else { return };
    let handle = queue.handle();
    let Ok(manager) = globals.bind(&handle, FIRST_VERSION..=FIRST_VERSION, ()) else { return };
    let mut follower = Follower { manager, outputs: HashMap::new(), changes };
    for global in globals.contents().clone_list() {
        follower.found(globals.registry(), &handle, (global.name, &global.interface, global.version));
    }
    while !follower.changes.is_closed() && queue.blocking_dispatch(&mut follower).is_ok() {}
}

impl Follower {
    fn found(&mut self, registry: &WlRegistry, handle: &QueueHandle<Self>, (name, kind, version): (u32, &str, u32)) {
        if kind == WlOutput::interface().name && version >= NAMES_ITSELF {
            self.outputs.insert(name, registry.bind(name, NAMES_ITSELF, handle, ()));
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Follower {
    fn event(
        follower: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } => {
                follower.found(registry, handle, (name, &interface, version));
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(output) = follower.outputs.remove(&name) {
                    output.release();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, ()> for Follower {
    fn event(
        follower: &mut Self,
        output: &WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            follower.manager.get_output_power(output, handle, name);
        }
    }
}

impl Dispatch<ZwlrOutputPowerV1, String> for Follower {
    fn event(
        follower: &mut Self,
        power: &ZwlrOutputPowerV1,
        event: zwlr_output_power_v1::Event,
        output: &String,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_output_power_v1::Event::Mode { mode: WEnum::Value(mode) } => {
                let _ = follower.changes.unbounded_send(Power { output: output.clone(), on: mode == Mode::On });
            }
            zwlr_output_power_v1::Event::Failed => power.destroy(),
            _ => {}
        }
    }
}

delegate_noop!(Follower: ZwlrOutputPowerManagerV1);
