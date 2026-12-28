use std::path::Path;
use std::process::ExitCode;

const UDEV_PROPERTY: &str = "NOVA_BATTERY=1";

fn main() -> ExitCode {
    let Some(hidraw) = std::env::args_os().nth(1) else {
        eprintln!("usage: nova-battery-node <a hidraw node's folder in /sys>");
        return ExitCode::FAILURE;
    };
    if nova_peripherals::reads_batteries_from(Path::new(&hidraw)) {
        println!("{UDEV_PROPERTY}");
    }
    ExitCode::SUCCESS
}
