//! How far the person's clock is from UTC. Lua's own `os.date` knows only that.

/// In seconds, at a time in seconds since 1970.
#[cfg(unix)]
pub fn offset(at: i64) -> i64 {
    let at = at as libc::time_t;
    // SAFETY: plain numbers and a pointer that is not read, for which zeros are valid.
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both pointers are to live values of the right types.
    if unsafe { libc::localtime_r(&at, &mut parts) }.is_null() { 0 } else { parts.tm_gmtoff as i64 }
}

/// The same, by the rule of now: the system tells no other without a zone's name.
#[cfg(windows)]
pub fn offset(_: i64) -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION};
    const DAYLIGHT: u32 = 2;
    // SAFETY: plain numbers, for which zeros are valid.
    let mut zone: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the pointer is to a live value of the right type.
    let now = unsafe { GetTimeZoneInformation(&mut zone) };
    let more = match now {
        TIME_ZONE_ID_INVALID => return 0,
        DAYLIGHT => zone.DaylightBias,
        _ => zone.StandardBias,
    };
    -60 * i64::from(zone.Bias + more)
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_clock_is_further_off_than_a_day() {
        for at in [0, 1_750_000_000, i64::from(i32::MAX)] {
            assert!(super::offset(at).abs() <= 86_400);
        }
    }
}
