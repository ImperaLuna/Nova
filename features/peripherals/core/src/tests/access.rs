use super::*;

const BATTERY_NODES: [&str; 6] = [
    "hidpp-c547.json",
    "keychron-0e20.json",
    "keychron-d026.json",
    "keychron-d026-mouse.json",
    "keychron-d030.json",
    "keychron-d064.json",
];
const KEYSTROKE_NODES: [&str; 2] = ["hidpp-c547-keys.json", "keychron-d030-keys.json"];

fn opened(recording: &fake_hidraw::Recording) -> bool {
    let dir = TempDir::new("peripherals-access");
    let sys = dir.join("sys");
    FakeHidraw::default().add(&sys, &dir.join("dev"), recording);
    reads_batteries_from(&sys.join("class/hidraw").join(&recording.node))
}

#[test]
fn nodes_with_a_battery_are_opened_to_the_user() {
    for name in BATTERY_NODES {
        assert!(opened(&fake_hidraw_recording(name)), "{name}");
    }
}

#[test]
fn nodes_with_keystrokes_stay_closed() {
    for name in KEYSTROKE_NODES {
        assert!(!opened(&fake_hidraw_recording(name)), "{name}");
    }
}

#[test]
fn a_receiver_the_kernel_drives_stays_closed() {
    let mut recording = fake_hidraw_recording("hidpp-c547.json");
    recording.driver = "logitech-djreceiver".into();
    assert!(!opened(&recording));
}

#[test]
fn a_keychron_keyboard_over_bluetooth_stays_closed() {
    let mut recording = fake_hidraw_recording("keychron-0e20.json");
    recording.hid = recording.hid.replacen("0003:", "0005:", 1);
    assert!(!opened(&recording));
}

#[test]
fn another_makers_battery_page_stays_closed() {
    let mut recording = fake_hidraw_recording("keychron-0e20.json");
    recording.hid = recording.hid.replacen(":3434:", ":1234:", 1);
    assert!(!opened(&recording));
}

#[test]
fn a_node_that_is_gone_stays_closed() {
    assert!(!reads_batteries_from(Path::new("/nonexistent/hidraw0")));
}
