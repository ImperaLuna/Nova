use super::*;
use crate::managers::others_running;

fn running(cmdline: &str, maps: &str, bus_name: Option<&'static str>) -> Vec<&'static str> {
    let dir = TempDir::new("bluetooth-managers");
    let bus = TestBus::start(&dir.join("bus"));
    let client = bus.connect();
    if let Some(name) = bus_name {
        zbus::block_on(client.request_name(name)).unwrap();
    }
    let process = dir.join("proc").join(std::process::id().to_string());
    std::fs::create_dir_all(&process).unwrap();
    std::fs::write(process.join("cmdline"), cmdline).unwrap();
    std::fs::write(process.join("maps"), maps).unwrap();
    let found = others_running(&Bus::Address(bus.address.clone()), &dir.join("proc")).unwrap();
    found.into_iter().map(|manager| manager.name).collect()
}

#[test]
fn known_managers_are_named_by_the_program_on_the_bus() {
    let applet = "/nix/store/x-python3/bin/python3.14\0/nix/store/x-blueman/bin/.blueman-applet-wrapped\0";
    assert_eq!(running(applet, "", None), ["Blueman"]);
    assert_eq!(running("/usr/bin/overskride\0", "", None), ["Overskride"]);
    assert_eq!(running("/usr/lib/bluetooth/bluetoothd\0", "", None), [""; 0]);
    assert_eq!(running("/usr/bin/cat\0--\0blueman-applet\0", "", None), [""; 0], "an argument isn't the program");
}

#[test]
fn bluemans_mechanism_counts_by_its_bus_name() {
    assert_eq!(running("/usr/bin/other\0", "", Some("org.blueman.Mechanism")), ["Blueman"]);
}

#[test]
fn kded_counts_only_with_bluedevil_loaded() {
    let kded = "/usr/bin/kded6\0";
    assert_eq!(
        running(kded, "7f00-7f01 r-xp 0 0:0 0 /usr/lib/qt6/plugins/kf6/kded/networkmanagement.so\n", None),
        [""; 0]
    );
    assert_eq!(
        running(kded, "7f00-7f01 r-xp 0 0:0 0 /usr/lib/qt6/plugins/kf6/kded/bluedevil.so\n", None),
        ["KDE's Bluedevil"]
    );
}

#[test]
fn a_bus_that_isnt_there_is_a_problem() {
    let missing = Bus::Address("unix:path=/nonexistent/bus".into());
    assert!(others_running(&missing, std::path::Path::new("/proc")).unwrap_err().contains("can't list"));
}
