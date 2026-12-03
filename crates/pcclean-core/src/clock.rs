//! Local-time formatting for logs (no date crate needed).

use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

const FILETIME_UNIX_OFFSET_SECS: u64 = 11_644_473_600;

/// Local date and time parts: (year, month, day, hour, minute, second).
pub fn local_parts(t: SystemTime) -> (u16, u16, u16, u16, u16, u16) {
    let unix = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let ticks =
        (unix.as_secs() + FILETIME_UNIX_OFFSET_SECS) * 10_000_000 + u64::from(unix.subsec_nanos()) / 100;
    let ft = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: plain out-parameters on stack values.
    let ok = unsafe {
        FileTimeToSystemTime(&ft, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
    };
    if !ok {
        return (1970, 1, 1, 0, 0, 0);
    }
    (
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
        local.wSecond,
    )
}

/// `yyyy-MM-dd HH:mm`
pub fn format_local(t: SystemTime) -> String {
    let (y, mo, d, h, mi, _) = local_parts(t);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

/// `HH:mm:ss`
pub fn time_of_day(t: SystemTime) -> String {
    let (_, _, _, h, mi, s) = local_parts(t);
    format!("{h:02}:{mi:02}:{s:02}")
}

/// `yyyyMMdd-HHmmss`
pub fn stamp(t: SystemTime) -> String {
    let (y, mo, d, h, mi, s) = local_parts(t);
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}
