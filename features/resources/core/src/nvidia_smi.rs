use crate::gpu::GpuReading;
use nova_resources_api::Vram;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BINARY: &str = "nvidia-smi";
const QUERY: &str = "--query-gpu=utilization.gpu,temperature.gpu,memory.used,memory.total";
const MIB: u64 = 1024 * 1024;

pub fn find(path_var: &str) -> Option<PathBuf> {
    nova_paths::find_program(BINARY, path_var)
}

pub struct NvidiaSmi {
    child: Option<Child>,
    latest: Arc<Mutex<GpuReading>>,
}

impl NvidiaSmi {
    pub fn start(binary: &Path, path_var: &str, interval: Duration) -> std::io::Result<Self> {
        let mut child = Command::new(binary)
            .args([QUERY, "--format=csv,noheader,nounits", "--id=0"])
            .arg(format!("--loop-ms={}", interval.as_millis()))
            .env_clear()
            .env("PATH", path_var)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdout = child.stdout.take().ok_or_else(|| std::io::Error::other("no stdout pipe"))?;
        let latest = Arc::new(Mutex::new(GpuReading::default()));
        let shared = Arc::clone(&latest);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                *nova_base::lock(&shared) = parse(&line);
            }
        });
        Ok(Self { child: Some(child), latest })
    }

    pub fn latest(&self) -> GpuReading {
        *nova_base::lock(&self.latest)
    }
}

impl Drop for NvidiaSmi {
    // A driver stuck in the kernel can keep even a killed nvidia-smi from exiting, and this runs with resources' state locked:
    // https://linear.app/imperaluna/issue/IMP-82
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            std::thread::spawn(move || child.wait());
        }
    }
}

fn parse(line: &str) -> GpuReading {
    let mut fields = line.split(',').map(str::trim);
    let busy = fields.next().and_then(number).filter(|percent| *percent <= 100.0);
    let temperature = fields.next().and_then(number);
    let mut bytes = || fields.next()?.parse::<u64>().ok()?.checked_mul(MIB);
    let (used, total) = (bytes(), bytes());
    GpuReading { busy, temperature, vram: used.zip(total).map(|(used, total)| Vram { used, total }) }
}

fn number(field: &str) -> Option<f32> {
    field.parse::<f32>().ok().filter(|number| number.is_finite() && *number >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_test_support::wait_until;

    #[test]
    fn parses_its_lines() {
        let vram = Vram { used: 3672 * MIB, total: 8188 * MIB };
        let full = GpuReading { busy: Some(6.0), temperature: Some(43.41), vram: Some(vram) };
        assert_eq!(parse("6, 43.41, 3672, 8188\n"), full);
        assert_eq!(parse("[N/A], 44, [N/A], 8188"), GpuReading { temperature: Some(44.0), ..GpuReading::default() });
        assert_eq!(parse("101, [N/A], 3672, 8188"), GpuReading { vram: Some(vram), ..GpuReading::default() });
        assert_eq!(parse("100"), GpuReading { busy: Some(100.0), ..GpuReading::default() });
        assert_eq!(parse("No devices were found"), GpuReading::default());
    }

    #[test]
    fn follows_what_it_prints_and_stops_with_it() {
        let dir = nova_test_support::TempDir::new("nvidia-smi");
        let script =
            nova_test_support::write_program(&dir, BINARY, "echo 7, 40, 1, 2\necho 42, 41, 1, 2\nexec sleep 60");
        let path_var = format!("{}:{}", dir.display(), std::env::var("PATH").unwrap_or_default());
        assert_eq!(find(&path_var), Some(script.clone()));

        let smi = NvidiaSmi::start(&script, &path_var, Duration::from_secs(2)).unwrap();
        let pid = smi.child.as_ref().unwrap().id();
        wait_until(Duration::from_secs(5), "the second line", || smi.latest().busy == Some(42.0));
        drop(smi);
        wait_until(Duration::from_secs(5), "it to be stopped and reaped", || {
            !Path::new(&format!("/proc/{pid}")).exists()
        });
    }
}
