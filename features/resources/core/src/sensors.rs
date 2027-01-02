use crate::gpu::GpuReading;
use nova_resources_api::Vram;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const CPU_SENSORS: [(&str, Option<&str>); 5] = [
    ("k10temp", Some("Tctl")),
    ("zenpower", Some("Tdie")),
    ("coretemp", Some("Package id 0")),
    ("cpu_thermal", None),
    ("acpitz", None),
];
const AMD_SENSOR: &str = "edge";
const MILLIDEGREES: f32 = 1000.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Temperature(PathBuf);

impl Temperature {
    pub fn find(sys_root: &Path) -> Option<Self> {
        let devices = entries(&sys_root.join("class/hwmon"));
        let name =
            |device: &Path| std::fs::read_to_string(device.join("name")).ok().map(|name| name.trim().to_string());
        CPU_SENSORS.iter().find_map(|(driver, label)| {
            let device = devices.iter().find(|device| name(device).as_deref() == Some(*driver))?;
            input_for(device, *label).map(Self)
        })
    }

    pub fn read(&self) -> Option<f32> {
        let millidegrees: f32 = number(&self.0)?;
        Some(millidegrees / MILLIDEGREES)
    }
}

fn input_for(device: &Path, label: Option<&str>) -> Option<PathBuf> {
    let mut inputs = entries(device);
    inputs.retain(|path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("temp") && name.ends_with("_input"))
    });
    inputs.sort();
    let labelled = label.and_then(|label| {
        inputs.iter().find(|input| {
            let label_file = input.to_string_lossy().replace("_input", "_label");
            std::fs::read_to_string(label_file).is_ok_and(|text| text.trim() == label)
        })
    });
    labelled.or(inputs.first()).cloned()
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok).map(|entry| entry.path()).collect()
}

fn number<Number: FromStr>(file: &Path) -> Option<Number> {
    std::fs::read_to_string(file).ok()?.trim().parse().ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AmdCard {
    device: PathBuf,
    temperature: Option<Temperature>,
}

impl AmdCard {
    pub fn find(sys_root: &Path) -> Option<Self> {
        let mut cards = entries(&sys_root.join("class/drm"));
        cards.retain(|card| {
            card.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("card"))
                .is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        });
        cards.sort();
        let device = cards.into_iter().map(|card| card.join("device")).find(|device| busy_file(device).is_file())?;
        let temperature = entries(&device.join("hwmon"))
            .iter()
            .find_map(|sensors| input_for(sensors, Some(AMD_SENSOR)))
            .map(Temperature);
        Some(Self { device, temperature })
    }

    pub fn read(&self) -> GpuReading {
        let used = number(&self.device.join("mem_info_vram_used"));
        let total = number(&self.device.join("mem_info_vram_total"));
        GpuReading {
            busy: number(&busy_file(&self.device)),
            temperature: self.temperature.as_ref().and_then(Temperature::read),
            vram: used.zip(total).map(|(used, total)| Vram { used, total }),
        }
    }
}

fn busy_file(device: &Path) -> PathBuf {
    device.join("gpu_busy_percent")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sysfs(name: &str, files: &[(&str, &str)]) -> nova_test_support::TempDir {
        let root = nova_test_support::TempDir::new(&format!("sensors-{name}"));
        for (path, text) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn picks_the_cpu_package_sensor() {
        let root = sysfs(
            "amd",
            &[
                ("class/hwmon/hwmon0/name", "nvme\n"),
                ("class/hwmon/hwmon0/temp1_input", "38850\n"),
                ("class/hwmon/hwmon1/name", "amdgpu\n"),
                ("class/hwmon/hwmon1/temp1_input", "45000\n"),
                ("class/hwmon/hwmon2/name", "k10temp\n"),
                ("class/hwmon/hwmon2/temp1_input", "52125\n"),
                ("class/hwmon/hwmon2/temp1_label", "Tctl\n"),
                ("class/hwmon/hwmon2/temp3_input", "47000\n"),
                ("class/hwmon/hwmon2/temp3_label", "Tccd1\n"),
            ],
        );
        let sensor = Temperature::find(&root).unwrap();
        assert_eq!(sensor.read(), Some(52.125));

        let root = sysfs(
            "intel",
            &[
                ("class/hwmon/hwmon3/name", "acpitz\n"),
                ("class/hwmon/hwmon3/temp1_input", "27800\n"),
                ("class/hwmon/hwmon5/name", "coretemp\n"),
                ("class/hwmon/hwmon5/temp1_input", "61000\n"),
                ("class/hwmon/hwmon5/temp1_label", "Core 0\n"),
                ("class/hwmon/hwmon5/temp2_input", "64000\n"),
                ("class/hwmon/hwmon5/temp2_label", "Package id 0\n"),
            ],
        );
        assert_eq!(Temperature::find(&root).and_then(|sensor| sensor.read()), Some(64.0));
    }

    #[test]
    fn no_cpu_sensor_is_none() {
        let root = sysfs("none", &[("class/hwmon/hwmon0/name", "nvme\n"), ("class/hwmon/hwmon0/temp1_input", "1\n")]);
        assert_eq!(Temperature::find(&root), None);
        assert_eq!(Temperature::find(Path::new("/nonexistent")), None);
    }

    #[test]
    fn every_gpu_reading_is_from_the_first_card_that_reports_its_use() {
        let root = sysfs(
            "gpu",
            &[
                ("class/hwmon/hwmon0/name", "amdgpu\n"),
                ("class/hwmon/hwmon0/temp1_input", "31000\n"),
                ("class/drm/card0-DP-1/status", "connected\n"),
                ("class/drm/card0/device/vendor", "0x8086\n"),
                ("class/drm/card1/device/gpu_busy_percent", "18\n"),
                ("class/drm/card1/device/mem_info_vram_used", "1610612736\n"),
                ("class/drm/card1/device/mem_info_vram_total", "17163091968\n"),
                ("class/drm/card1/device/hwmon/hwmon4/temp1_input", "46000\n"),
                ("class/drm/card1/device/hwmon/hwmon4/temp1_label", "edge\n"),
                ("class/drm/card1/device/hwmon/hwmon4/temp2_input", "53000\n"),
                ("class/drm/card1/device/hwmon/hwmon4/temp2_label", "junction\n"),
                ("class/drm/card2/device/gpu_busy_percent", "90\n"),
                ("class/drm/card2/device/mem_info_vram_used", "1\n"),
            ],
        );
        let reading = AmdCard::find(&root).unwrap().read();
        let vram = Vram { used: 1_610_612_736, total: 17_163_091_968 };
        assert_eq!(reading, GpuReading { busy: Some(18.0), temperature: Some(46.0), vram: Some(vram) });
    }

    #[test]
    fn a_card_without_memory_or_a_sensor_still_reports_its_use() {
        let root = sysfs("gpu-busy-only", &[("class/drm/card0/device/gpu_busy_percent", "18\n")]);
        let reading = AmdCard::find(&root).unwrap().read();
        assert_eq!(reading, GpuReading { busy: Some(18.0), ..GpuReading::default() });
        assert_eq!(AmdCard::find(Path::new("/nonexistent")), None);
    }
}
