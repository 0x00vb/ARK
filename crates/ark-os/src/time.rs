//! Local time and the current time in milliseconds (`now_ms`).

/// Unix time in milliseconds, `0` when the clock is before 1970.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// How long something took, as a person says it: `340ms`, `45s`, `1m`, `2m 31s`, `1h 5m`,
/// `2d 3h`. The page's `duration` (`web/js/dom.js`) writes the same.
pub fn duration(ms: u64) -> String {
    if ms < 1000 {
        return format!("{ms}ms");
    }
    let s = (ms + 500) / 1000;
    let (big, rest, unit, small) = match s {
        0..=59 => return format!("{s}s"),
        60..=3599 => (s / 60, s % 60, "m", "s"),
        3600..=86_399 => (s / 3600, s % 3600 / 60, "h", "m"),
        _ => (s / 86_400, s % 86_400 / 3600, "d", "h"),
    };
    if rest == 0 {
        format!("{big}{unit}")
    } else {
        format!("{big}{unit} {rest}{small}")
    }
}

/// Seconds east of UTC in local time at Unix time `secs`, daylight saving included. `0` when
/// the system cannot say.
pub fn local_offset(secs: i64) -> i64 {
    sys::local_offset(secs)
}

#[cfg(unix)]
mod sys {
    pub fn local_offset(secs: i64) -> i64 {
        let t = secs as libc::time_t;
        // SAFETY: localtime_r only writes the `tm` it is given.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                return 0;
            }
            tm.tm_gmtoff as i64
        }
    }
}

#[cfg(windows)]
mod sys {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };

    /// 100 ns ticks between 1601-01-01 (Windows) and 1970-01-01 (Unix).
    const EPOCH_DIFF: i64 = 116_444_736_000_000_000;

    pub fn local_offset(secs: i64) -> i64 {
        let ticks = secs.saturating_mul(10_000_000).saturating_add(EPOCH_DIFF);
        let utc_ft = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        // SAFETY: plain conversions between structs on the stack.
        unsafe {
            let mut utc: SYSTEMTIME = std::mem::zeroed();
            let mut local: SYSTEMTIME = std::mem::zeroed();
            let mut local_ft: FILETIME = std::mem::zeroed();
            if FileTimeToSystemTime(&utc_ft, &mut utc) == 0
                || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
                || SystemTimeToFileTime(&local, &mut local_ft) == 0
            {
                return 0;
            }
            let local_ticks =
                ((local_ft.dwHighDateTime as i64) << 32) | local_ft.dwLowDateTime as i64;
            (local_ticks - ticks) / 10_000_000
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_offset_is_within_a_day_and_whole_minutes() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let o = super::local_offset(now);
        assert!(o.abs() <= 14 * 3600, "{o}");
        assert_eq!(o % 60, 0, "{o}");
    }
}

#[cfg(test)]
mod duration_tests {
    use super::duration;

    #[test]
    fn reads_as_a_person_says_it() {
        for (ms, words) in [
            (340, "340ms"),
            (45_000, "45s"),
            (60_000, "1m"),
            (151_000, "2m 31s"),
            (3_600_000, "1h"),
            (3_900_000, "1h 5m"),
            (183_600_000, "2d 3h"),
        ] {
            assert_eq!(duration(ms), words);
        }
    }
}
