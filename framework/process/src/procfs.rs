use std::path::Path;

pub const PROC: &str = "/proc";
pub const CGROUPS: &str = "/sys/fs/cgroup";

pub fn pss_kib(proc_root: &Path, pid: u32) -> Option<u64> {
    parse_pss_kib(&std::fs::read_to_string(proc_root.join(pid.to_string()).join("smaps_rollup")).ok()?)
}

fn parse_pss_kib(smaps_rollup: &str) -> Option<u64> {
    smaps_rollup.lines().find_map(|line| line.strip_prefix("Pss:")?.trim().strip_suffix("kB")?.trim().parse().ok())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub session: u32,
    pub started: u64,
}

impl Stat {
    pub fn read(proc_root: &Path, pid: u32) -> Option<Self> {
        Self::parse(&std::fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?)
    }

    // The fields after the name count from the third, `state`:
    // https://man7.org/linux/man-pages/man5/proc_pid_stat.5.html
    fn parse(stat: &str) -> Option<Self> {
        const SESSION: usize = 6 - 3;
        const START_TIME: usize = 22 - 3;
        let (_, after_name) = stat.rsplit_once(')')?;
        let fields: Vec<&str> = after_name.split_whitespace().collect();
        Some(Self { session: fields.get(SESSION)?.parse().ok()?, started: fields.get(START_TIME)?.parse().ok()? })
    }
}

pub fn boot_time() -> Option<u64> {
    parse_boot_time(&std::fs::read_to_string(Path::new(PROC).join("stat")).ok()?)
}

fn parse_boot_time(stat: &str) -> Option<u64> {
    stat.lines().find_map(|line| line.strip_prefix("btime ")?.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_pss() {
        assert!(pss_kib(Path::new(PROC), std::process::id()).is_some_and(|kib| kib > 0));
        assert_eq!(pss_kib(Path::new(PROC), u32::MAX), None);
        assert_eq!(parse_pss_kib("Rss:  2048 kB\nPss:   1536 kB\n"), Some(1536));
        assert_eq!(parse_pss_kib("Rss:  2048 kB\n"), None);
    }

    #[test]
    fn a_stat_tells_the_session_and_the_start() {
        let stat = "4242 (Web Content (x)) S 1 4240 4100 0 -1 4194560 2954 0 0 0 610 40 0 0 20 0 30 0 5221 2510000000";
        assert_eq!(Stat::parse(stat), Some(Stat { session: 4100, started: 5221 }));
        assert_eq!(Stat::parse("1 (init) S 0"), None);
        assert!(Stat::read(Path::new(PROC), std::process::id()).is_some_and(|stat| stat.started > 0));
    }

    #[test]
    fn boot_time_from_proc_stat() {
        let stat = "cpu  1 2 3 4 5 6 7 0 0 0\nintr 0\nctxt 9\nbtime 1793000000\nprocesses 1\n";
        assert_eq!(parse_boot_time(stat), Some(1_793_000_000));
        assert_eq!(parse_boot_time("cpu 1 2 3\n"), None);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        assert!(boot_time().is_some_and(|booted| booted > 0 && booted <= now));
    }
}
