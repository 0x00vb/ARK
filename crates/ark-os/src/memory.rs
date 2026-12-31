//! The memory this process may use and what of it is free, for how much runs at once.

/// Assumed where the system does not say (Windows, for now).
const UNKNOWN: u64 = 8;

/// What one agent program costs (measured 2026-12-31: 19 of them used 3.8 GB).
const AGENT: u64 = 256 << 20;

/// What [`room`] answers, so a test can say it.
pub type Room = std::sync::Arc<dyn Fn() -> i64 + Send + Sync>;

/// How many more agents this computer has memory for now. Zero or less: none, and below zero
/// by about as many as it is short. Unbounded where the system does not say.
pub fn room() -> i64 {
    bytes()
        .zip(free())
        .map_or(i64::MAX, |(all, free)| fit(all, free))
}

/// What is free, less an eighth of it all kept for the person, by what an agent costs.
fn fit(all: u64, free: u64) -> i64 {
    (free as i64 - (all / 8) as i64).div_euclid(AGENT as i64)
}

/// GiB of memory this process may use, rounded up: the computer's, or less where a container or
/// a service has a cap (Linux control groups).
pub fn gib() -> u64 {
    bytes().map_or(UNKNOWN, |b| b.div_ceil(1 << 30))
}

#[cfg(target_os = "macos")]
fn bytes() -> Option<u64> {
    let mut out = 0u64;
    let mut len = std::mem::size_of::<u64>();
    // SAFETY: `hw.memsize` is a u64; `out` and `len` say so and outlive the call.
    let ok = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&mut out as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (ok == 0 && out > 0).then_some(out)
}

/// The share the system says is available (what `memory_pressure` shows), of all of it.
#[cfg(target_os = "macos")]
fn free() -> Option<u64> {
    let mut percent = 0u32;
    let mut len = std::mem::size_of::<u32>();
    // SAFETY: `kern.memorystatus_level` is a 32-bit number; `percent` and `len` say so and
    // outlive the call.
    let ok = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_level".as_ptr(),
            (&mut percent as *mut u32).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (ok == 0).then_some(bytes()? / 100 * u64::from(percent))
}

#[cfg(target_os = "linux")]
fn bytes() -> Option<u64> {
    linux(std::path::Path::new("/"))
}

#[cfg(target_os = "linux")]
fn free() -> Option<u64> {
    linux_free(std::path::Path::new("/"))
}

#[cfg(windows)]
fn status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: all zeros is a valid value of this plain struct of numbers.
    let mut s: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    s.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `s` says its own size and outlives the call.
    (unsafe { GlobalMemoryStatusEx(&mut s) } != 0).then_some(s)
}

#[cfg(windows)]
fn bytes() -> Option<u64> {
    status().map(|s| s.ullTotalPhys)
}

#[cfg(windows)]
fn free() -> Option<u64> {
    status().map(|s| s.ullAvailPhys)
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn bytes() -> Option<u64> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn free() -> Option<u64> {
    None
}

/// The control groups that may cap this process: its own and each one above it (v2), and the
/// one a container sees (v1). Each as its folder and the files of its cap and its use.
#[cfg(any(target_os = "linux", test))]
fn groups(root: &std::path::Path) -> Vec<(String, &'static str, &'static str)> {
    let own = std::fs::read_to_string(root.join("proc/self/cgroup")).unwrap_or_default();
    let own = own.lines().find_map(|l| l.strip_prefix("0::/"));
    std::path::Path::new(own.unwrap_or(""))
        .ancestors()
        .map(|g| {
            let dir = format!("sys/fs/cgroup/{}", g.display());
            (dir, "memory.max", "memory.current")
        })
        .chain([(
            "sys/fs/cgroup/memory".into(),
            "memory.limit_in_bytes",
            "memory.usage_in_bytes",
        )])
        .collect()
}

/// The line of `path` under `root` that starts with `name`, as a number.
#[cfg(any(target_os = "linux", test))]
fn field(root: &std::path::Path, path: &str, name: &str) -> Option<u64> {
    let text = std::fs::read_to_string(root.join(path)).ok()?;
    let line = text.lines().find_map(|l| l.strip_prefix(name))?;
    line.split_whitespace().next()?.parse().ok()
}

/// What the computer says is available, or less where a cap leaves less. File cache a group
/// can give back does not count as used.
#[cfg(any(target_os = "linux", test))]
fn linux_free(root: &std::path::Path) -> Option<u64> {
    let whole = field(root, "proc/meminfo", "MemAvailable:").map(|kib| kib * 1024);
    let left = groups(root).into_iter().filter_map(|(dir, cap, used)| {
        let cap = field(root, &format!("{dir}/{cap}"), "")?;
        let used = field(root, &format!("{dir}/{used}"), "")?;
        let cache = field(root, &format!("{dir}/memory.stat"), "inactive_file ").unwrap_or(0);
        Some(cap.saturating_sub(used.saturating_sub(cache)))
    });
    whole.into_iter().chain(left).min()
}

/// The computer's memory or the smallest cap on this process, read under `root`: of its own
/// control group and each one above it (v2), or of the one a container sees (v1).
#[cfg(any(target_os = "linux", test))]
fn linux(root: &std::path::Path) -> Option<u64> {
    let whole = field(root, "proc/meminfo", "MemTotal:").map(|kib| kib * 1024);
    // A cap of "max" is no number: no cap.
    let caps = groups(root)
        .into_iter()
        .filter_map(|(dir, cap, _)| field(root, &format!("{dir}/{cap}"), ""));
    whole.into_iter().chain(caps).min()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(files: &[(&str, &str)]) -> Option<u64> {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        linux(root.path())
    }

    #[test]
    fn a_cap_counts_and_the_smallest_one_wins() {
        let host = (
            "proc/meminfo",
            "MemTotal:        4000000 kB\nMemFree: 1 kB\n",
        );
        let whole = 4_000_000 * 1024;
        assert_eq!(computer(&[host]), Some(whole));
        assert_eq!(computer(&[]), None);
        // A container sees its own group as the root.
        let own = ("proc/self/cgroup", "0::/\n");
        let cap = ("sys/fs/cgroup/memory.max", "1073741824\n");
        assert_eq!(computer(&[host, own, cap]), Some(1 << 30));
        // A service: the cap of the group above it holds too.
        let own = ("proc/self/cgroup", "0::/user.slice/ark.service\n");
        let none = ("sys/fs/cgroup/user.slice/ark.service/memory.max", "max\n");
        let above = ("sys/fs/cgroup/user.slice/memory.max", "2147483648\n");
        assert_eq!(computer(&[host, own, none]), Some(whole));
        assert_eq!(computer(&[host, own, none, above]), Some(2 << 30));
        // v1 writes a huge number for no cap.
        let v1 = "sys/fs/cgroup/memory/memory.limit_in_bytes";
        assert_eq!(computer(&[host, (v1, "9223372036854771712")]), Some(whole));
        assert_eq!(computer(&[host, (v1, "536870912")]), Some(512 << 20));
    }

    #[test]
    fn what_is_free_leaves_the_person_their_share() {
        let gib = 1 << 30;
        assert_eq!(fit(48 * gib, 26 * gib), 80);
        assert_eq!(fit(8 * gib, gib), 0);
        assert_eq!(fit(8 * gib, gib / 2), -2);
    }

    #[test]
    fn a_cap_leaves_what_it_has_not_used() {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = root.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("proc/meminfo", "MemTotal: 4000 kB\nMemAvailable: 3000 kB\n");
        assert_eq!(linux_free(root.path()), Some(3000 * 1024));
        write("sys/fs/cgroup/memory.max", "1000\n");
        write("sys/fs/cgroup/memory.current", "900\n");
        write("sys/fs/cgroup/memory.stat", "anon 1\ninactive_file 300\n");
        assert_eq!(linux_free(root.path()), Some(400));
    }

    #[test]
    fn this_computer_has_some() {
        assert!(gib() >= 1);
        assert!(room() < i64::MAX, "the system says what is free");
    }
}
