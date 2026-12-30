//! The memory this process may use, for how much runs at once.

/// Assumed where the system does not say (Windows, for now).
const UNKNOWN: u64 = 8;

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

#[cfg(target_os = "linux")]
fn bytes() -> Option<u64> {
    linux(std::path::Path::new("/"))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn bytes() -> Option<u64> {
    None
}

/// The computer's memory or the smallest cap on this process, read under `root`: of its own
/// control group and each one above it (v2), or of the one a container sees (v1).
#[cfg(any(target_os = "linux", test))]
fn linux(root: &std::path::Path) -> Option<u64> {
    let read = |path: &str| std::fs::read_to_string(root.join(path)).ok();
    let whole = read("proc/meminfo").and_then(|text| {
        let line = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
        let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
        Some(kib * 1024)
    });
    let own = read("proc/self/cgroup").unwrap_or_default();
    let own = own.lines().find_map(|l| l.strip_prefix("0::/"));
    let groups = std::path::Path::new(own.unwrap_or("")).ancestors();
    // A cap of "max" is no number: no cap.
    let caps = groups
        .map(|g| format!("sys/fs/cgroup/{}/memory.max", g.display()))
        .chain(["sys/fs/cgroup/memory/memory.limit_in_bytes".into()])
        .filter_map(|path| read(&path)?.trim().parse().ok());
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
    fn this_computer_has_some() {
        assert!(gib() >= 1);
    }
}
