//! Human-readable sizes and dates for the file list.

use std::time::SystemTime;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{
        DYNAMIC_TIME_ZONE_INFORMATION, FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx,
    },
};

/// Binary units (1 KiB = 1024 B), shown with the familiar short labels.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Local time as `YYYY-MM-DD HH:MM`; empty, like a missing date, for a time
/// with no calendar date.
pub fn format_time(time: SystemTime) -> String {
    #[cfg(not(windows))]
    return format_in(
        time,
        &zone_or_file(jiff::tz::TimeZone::try_system(), "/etc/localtime"),
    );
    #[cfg(windows)]
    return format_in(time, None);
}

/// `zone`, or the one in `file` when it failed: a `TZ` that names no zone
/// leaves the system's, not UTC.
#[cfg(not(windows))]
fn zone_or_file(zone: Result<jiff::tz::TimeZone, jiff::Error>, file: &str) -> jiff::tz::TimeZone {
    use jiff::tz::TimeZone;

    zone.unwrap_or_else(|_| {
        std::fs::read(file)
            .ok()
            .and_then(|data| TimeZone::tzif("localtime", &data).ok())
            .unwrap_or(TimeZone::UTC)
    })
}

#[cfg(not(windows))]
fn format_in(time: SystemTime, zone: &jiff::tz::TimeZone) -> String {
    let Ok(instant) = jiff::Timestamp::try_from(time) else {
        return String::new();
    };
    let local = zone.to_datetime(instant);
    date_and_minute(
        local.year().into(),
        local.month() as u16,
        local.day() as u16,
        local.hour() as u16,
        local.minute() as u16,
    )
}

/// `zone` is None for the one Windows is set to. Its DST rules are those of the
/// time's own year.
#[cfg(windows)]
fn format_in(time: SystemTime, zone: Option<&DYNAMIC_TIME_ZONE_INFORMATION>) -> String {
    /// 1970 in the 100 ns ticks a FILETIME counts from 1601.
    const UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
    let since_epoch = match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => (after.as_nanos() / 100) as i128,
        Err(before) => -(before.duration().as_nanos().div_ceil(100) as i128),
    };
    let Ok(ticks) = u64::try_from(UNIX_EPOCH_TICKS + since_epoch) else {
        return String::new();
    };
    let file = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    let zone = zone.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: both pointers are to live values of the types the call takes.
    if unsafe { FileTimeToSystemTime(&file, &mut utc) } == 0 {
        return String::new();
    }
    // SAFETY: `zone` is null or borrowed for the whole call, as are `utc` and `local`.
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(zone, &utc, &mut local) } == 0 {
        return String::new();
    }
    date_and_minute(
        local.wYear.into(),
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
    )
}

fn date_and_minute(year: i32, month: u16, day: u16, hour: u16, minute: u16) -> String {
    // Four digits, and a sign outside 0..=9999.
    let year = match year {
        0..=9999 => format!("{year:04}"),
        _ => format!("{year:+05}"),
    };
    format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Central European time: UTC+1, and UTC+2 from March to October.
    #[cfg(not(windows))]
    fn in_central_europe(time: SystemTime) -> String {
        let zone = jiff::tz::TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        format_in(time, &zone)
    }

    #[cfg(windows)]
    fn in_central_europe(time: SystemTime) -> String {
        use windows_sys::Win32::System::Time::EnumDynamicTimeZoneInformation;

        let zone = (0..)
            .map_while(|index| {
                let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
                // SAFETY: `zone` is a live value of the type the call fills.
                let status = unsafe { EnumDynamicTimeZoneInformation(index, &mut zone) };
                (status == 0).then_some(zone)
            })
            .find(|zone| {
                let name = zone.TimeZoneKeyName.split(|&unit| unit == 0).next();
                String::from_utf16_lossy(name.unwrap_or_default()) == "Romance Standard Time"
            })
            .expect("Windows knows Romance Standard Time");
        format_in(time, Some(&zone))
    }

    #[test]
    fn a_time_is_shown_in_its_zone_in_summer_and_winter() {
        let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        // 2026-07-15 and 2026-01-15, both 12:34:56 UTC.
        assert_eq!(in_central_europe(at(1_784_118_896)), "2026-07-15 14:34");
        assert_eq!(in_central_europe(at(1_768_480_496)), "2026-01-15 13:34");
    }

    #[cfg(not(windows))]
    #[test]
    fn a_tz_that_names_no_zone_leaves_the_system_one() {
        use jiff::tz::TimeZone;

        let failed = || TimeZone::posix("Not/AZone");
        let epoch = SystemTime::UNIX_EPOCH;
        let zone = zone_or_file(failed(), "/usr/share/zoneinfo/Asia/Kolkata");
        assert_eq!(format_in(epoch, &zone), "1970-01-01 05:30");
        let zone = zone_or_file(failed(), "/nonexistent");
        assert_eq!(format_in(epoch, &zone), "1970-01-01 00:00");
    }

    #[test]
    fn a_time_before_1970_rounds_down_to_its_minute() {
        for before in [Duration::from_secs(30), Duration::from_millis(500)] {
            let time = SystemTime::UNIX_EPOCH - before;
            assert_eq!(in_central_europe(time), "1970-01-01 00:59");
        }
    }

    /// Windows dates start in 1601.
    #[cfg(windows)]
    #[test]
    fn a_time_before_windows_dates_shows_no_date() {
        let before = Duration::from_secs(12_000_000_000);
        if let Some(time) = SystemTime::UNIX_EPOCH.checked_sub(before) {
            assert_eq!(format_time(time), "");
        }
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(0), "0 B");
        assert_eq!(format_size(1023), "1023 B");
        assert_eq!(format_size(1024), "1.0 KB");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(format_size(3 * 1024u64.pow(3)), "3.0 GB");
    }

    #[test]
    fn time_has_minute_precision() {
        let s = format_time(SystemTime::UNIX_EPOCH);
        assert_eq!(s.len(), "1970-01-01 00:00".len());
        assert!(s.starts_with("1970-01-01") || s.starts_with("1969-12-31"));
    }

    #[test]
    fn a_time_out_of_range_shows_no_date() {
        let far = Duration::from_secs(i64::MAX as u64 / 2);
        let epoch = SystemTime::UNIX_EPOCH;
        let times = [epoch.checked_add(far), epoch.checked_sub(far)];
        for time in times.into_iter().flatten() {
            assert_eq!(format_time(time), "");
        }
    }
}
