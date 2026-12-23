use super::{CALL_TIMEOUT, DBUS_NAME, DBUS_PATH};
use nova_apps::program_name;
use nova_session_bus::Bus;
use std::collections::BTreeSet;
use std::path::Path;
use zbus::Connection;

const PROGRAM_ARGS: usize = 2;

#[derive(Debug, PartialEq)]
pub struct Manager {
    pub name: &'static str,
    pub turn_off: &'static str,
    pub nixos_option: Option<&'static str>,
    programs: &'static [&'static str],
    bus_name: Option<&'static str>,
    plugin: Option<&'static str>,
}

pub const KNOWN: &[Manager] = &[
    Manager {
        name: "Blueman",
        turn_off: "quit it and uninstall it",
        nixos_option: Some("services.blueman.enable = false;"),
        programs: &["blueman-applet", "blueman-tray", "blueman-manager"],
        bus_name: Some("org.blueman.Mechanism"),
        plugin: None,
    },
    Manager {
        name: "KDE's Bluedevil",
        turn_off: "turn Bluetooth off under Background Services in KDE's System Settings",
        nixos_option: None,
        programs: &["kded5", "kded6"],
        bus_name: None,
        plugin: Some("bluedevil"),
    },
    Manager {
        name: "GNOME Shell",
        turn_off: "log out of GNOME",
        nixos_option: None,
        programs: &["gnome-shell"],
        bus_name: None,
        plugin: None,
    },
    Manager {
        name: "Blueberry",
        turn_off: "quit it and uninstall it",
        nixos_option: None,
        programs: &["blueberry", "blueberry-tray", "blueberry-obex-agent", "blueberry-tray.py", "blueberry.py"],
        bus_name: None,
        plugin: None,
    },
    Manager {
        name: "Overskride",
        turn_off: "quit it and uninstall it",
        nixos_option: None,
        programs: &["overskride"],
        bus_name: None,
        plugin: None,
    },
];

impl Manager {
    fn runs_as(&self, process: &Process) -> bool {
        self.programs.iter().any(|program| process.programs.contains(*program))
            && self.plugin.is_none_or(|plugin| process.libraries.contains(plugin))
    }
}

struct Process {
    programs: BTreeSet<String>,
    libraries: String,
}

impl Process {
    fn read(proc_root: &Path, pid: u32) -> Self {
        let dir = proc_root.join(pid.to_string());
        let cmdline = std::fs::read(dir.join("cmdline")).unwrap_or_default();
        let args = cmdline.split(|&byte| byte == 0).take(PROGRAM_ARGS).map(String::from_utf8_lossy);
        Self {
            programs: args.filter_map(|arg| program_name(&arg)).collect(),
            libraries: std::fs::read_to_string(dir.join("maps")).unwrap_or_default(),
        }
    }
}

pub fn others_running(bus: &Bus, proc_root: &Path) -> Result<Vec<&'static Manager>, String> {
    let (names, pids) =
        zbus::block_on(clients(bus)).map_err(|e| format!("can't list the system bus's clients: {e}"))?;
    let processes: Vec<Process> = pids.into_iter().map(|pid| Process::read(proc_root, pid)).collect();
    let running = |manager: &&Manager| {
        manager.bus_name.is_some_and(|name| names.iter().any(|owned| owned == name))
            || processes.iter().any(|process| manager.runs_as(process))
    };
    Ok(KNOWN.iter().filter(running).collect())
}

async fn clients(bus: &Bus) -> zbus::Result<(Vec<String>, BTreeSet<u32>)> {
    let connection = bus.builder().method_timeout(CALL_TIMEOUT).build().await?;
    let names: Vec<String> = connection
        .call_method(Some(DBUS_NAME), DBUS_PATH, Some(DBUS_NAME), "ListNames", &())
        .await?
        .body()
        .deserialize()?;
    let mut pids = BTreeSet::new();
    for name in names.iter().filter(|name| name.starts_with(':')) {
        if let Some(pid) = pid_of(&connection, name).await? {
            pids.insert(pid);
        }
    }
    Ok((names, pids))
}

async fn pid_of(connection: &Connection, name: &str) -> zbus::Result<Option<u32>> {
    let asked = connection
        .call_method(Some(DBUS_NAME), DBUS_PATH, Some(DBUS_NAME), "GetConnectionUnixProcessID", &(name,))
        .await;
    match asked {
        Ok(reply) => Ok(Some(reply.body().deserialize()?)),
        Err(zbus::Error::MethodError(..)) => Ok(None),
        Err(e) => Err(e),
    }
}
