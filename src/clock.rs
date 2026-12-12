//! The system clock and the time zone rules that apply on a given date.

use std::io;

use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_sys::Win32::System::Time::{
    DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation,
    SystemTimeToTzSpecificLocalTimeEx, TIME_ZONE_ID_INVALID,
};

use crate::date::{DateTime, LocalDate};

/// Converts UTC moments into local wall-clock time.
///
/// Implementations must apply the rules that are in effect on the date of the
/// moment, so a daylight saving transition is resolved the way the operating
/// system would resolve it.
pub trait TimeZoneRules {
    /// Converts a UTC moment to local wall-clock time.
    fn utc_to_local(&self, utc: DateTime) -> io::Result<DateTime>;
}

/// The time zone currently configured for the signed-in user.
pub struct SystemTimeZone {
    information: DYNAMIC_TIME_ZONE_INFORMATION,
}

impl SystemTimeZone {
    /// Reads the active time zone from the system.
    pub fn current() -> io::Result<Self> {
        let mut information = DYNAMIC_TIME_ZONE_INFORMATION::default();
        // SAFETY: `information` is a writable output structure of the exact
        // size the API expects.
        let state = unsafe { GetDynamicTimeZoneInformation(&mut information) };
        if state == TIME_ZONE_ID_INVALID {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { information })
    }
}

impl TimeZoneRules for SystemTimeZone {
    fn utc_to_local(&self, utc: DateTime) -> io::Result<DateTime> {
        let input = SYSTEMTIME {
            wYear: u16::try_from(utc.date.year).unwrap_or(0),
            wMonth: utc.date.month as u16,
            wDayOfWeek: 0,
            wDay: utc.date.day as u16,
            wHour: utc.hour as u16,
            wMinute: utc.minute as u16,
            wSecond: utc.second as u16,
            wMilliseconds: 0,
        };
        let mut output = SYSTEMTIME::default();
        // SAFETY: all three pointers reference live, correctly sized structures
        // for the duration of the call.
        if unsafe { SystemTimeToTzSpecificLocalTimeEx(&self.information, &input, &mut output) } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(DateTime::new(
            LocalDate::new(
                i32::from(output.wYear),
                u32::from(output.wMonth),
                u32::from(output.wDay),
            ),
            u32::from(output.wHour),
            u32::from(output.wMinute),
            u32::from(output.wSecond),
        ))
    }
}

/// A time zone with a constant offset from UTC.
#[cfg(test)]
pub struct FixedOffset {
    pub offset_seconds: i64,
}

#[cfg(test)]
impl TimeZoneRules for FixedOffset {
    fn utc_to_local(&self, utc: DateTime) -> io::Result<DateTime> {
        Ok(DateTime::from_unix_seconds(
            utc.to_unix_seconds() + self.offset_seconds,
        ))
    }
}

/// Returns the current time as a POSIX timestamp in seconds.
pub fn now_unix_seconds() -> i64 {
    let mut file_time = FILETIME::default();
    // SAFETY: `file_time` is a writable output structure.
    unsafe { GetSystemTimeAsFileTime(&mut file_time) };
    let ticks = (u64::from(file_time.dwHighDateTime) << 32) | u64::from(file_time.dwLowDateTime);
    // FILETIME counts 100 ns intervals since 1601-01-01 UTC.
    (ticks / 10_000_000) as i64 - 11_644_473_600
}

#[cfg(test)]
mod tests {
    use super::{
        DateTime, FixedOffset, LocalDate, SystemTimeZone, TimeZoneRules, now_unix_seconds,
    };

    const CHINA: FixedOffset = FixedOffset {
        offset_seconds: 8 * 3_600,
    };

    #[test]
    fn fixed_offset_shifts_across_the_day_boundary() {
        let utc = DateTime::new(LocalDate::new(2026, 12, 12), 22, 55, 0);
        let local = CHINA.utc_to_local(utc).expect("conversion must succeed");
        assert_eq!(local, DateTime::new(LocalDate::new(2026, 12, 13), 6, 55, 0));
    }

    #[test]
    fn negative_offsets_shift_backwards() {
        let zone = FixedOffset {
            offset_seconds: -5 * 3_600,
        };
        let utc = DateTime::new(LocalDate::new(2026, 12, 13), 2, 0, 0);
        let local = zone.utc_to_local(utc).expect("conversion must succeed");
        assert_eq!(local, DateTime::new(LocalDate::new(2026, 12, 12), 21, 0, 0));
    }

    #[test]
    fn system_time_zone_agrees_with_the_system_clock() {
        let now = now_unix_seconds();
        assert!(now > 1_700_000_000, "clock looks unset: {now}");
        let zone = SystemTimeZone::current().expect("time zone must be readable");
        let local = zone
            .utc_to_local(DateTime::from_unix_seconds(now))
            .expect("conversion must succeed");
        let difference = local.to_unix_seconds() - now;
        assert!(
            difference.abs() <= 14 * 3_600,
            "offset {difference} is outside every real time zone"
        );
    }
}
