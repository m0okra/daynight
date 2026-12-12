//! Proleptic Gregorian calendar arithmetic with no dependency on the OS.

/// A calendar date without a time zone.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct LocalDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl LocalDate {
    /// Creates a date without validating it.
    pub const fn new(year: i32, month: u32, day: u32) -> Self {
        Self { year, month, day }
    }

    /// Returns the number of days since 1970-01-01.
    pub fn to_days(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// Builds a date from the number of days since 1970-01-01.
    pub fn from_days(days: i64) -> Self {
        let (year, month, day) = civil_from_days(days);
        Self {
            year: year as i32,
            month,
            day,
        }
    }

    /// Returns the date shifted by a whole number of days.
    pub fn plus_days(self, days: i64) -> Self {
        Self::from_days(self.to_days() + days)
    }

    /// Returns whether the date exists in the proleptic Gregorian calendar.
    #[cfg(test)]
    pub fn is_valid(self) -> bool {
        if !(1..=12).contains(&self.month) || self.day < 1 {
            return false;
        }
        let (year, month, day) = civil_from_days(self.to_days());
        year as i32 == self.year && month == self.month && day == self.day
    }
}

/// A wall-clock date and time without a time zone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DateTime {
    pub date: LocalDate,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl DateTime {
    /// Creates a date and time without validating it.
    pub const fn new(date: LocalDate, hour: u32, minute: u32, second: u32) -> Self {
        Self {
            date,
            hour,
            minute,
            second,
        }
    }

    /// Returns the equivalent POSIX timestamp, treating the value as UTC.
    #[cfg(test)]
    pub fn to_unix_seconds(self) -> i64 {
        self.date.to_days() * 86_400
            + i64::from(self.hour) * 3_600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    /// Builds a UTC date and time from a POSIX timestamp.
    pub fn from_unix_seconds(seconds: i64) -> Self {
        let days = seconds.div_euclid(86_400);
        let rest = seconds.rem_euclid(86_400);
        Self {
            date: LocalDate::from_days(days),
            hour: (rest / 3_600) as u32,
            minute: (rest % 3_600 / 60) as u32,
            second: (rest % 60) as u32,
        }
    }

    /// Formats the time of day as `HH:MM`.
    pub fn format_hh_mm(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// Returns the number of days since 1970-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = (year - era * 400) as u64;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 } as u64;
    let day_of_year = (153 * shifted_month + 2) / 5 + u64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era as i64 - 719_468
}

/// Returns the proleptic Gregorian date for a number of days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = (shifted - era * 146_097) as u64;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era as i64 + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * shifted_month + 2) / 5 + 1) as u32;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::{DateTime, LocalDate};

    #[test]
    fn round_trips_the_unix_epoch() {
        let epoch = LocalDate::new(1970, 1, 1);
        assert_eq!(epoch.to_days(), 0);
        assert_eq!(LocalDate::from_days(0), epoch);
    }

    #[test]
    fn round_trips_known_dates() {
        for (year, month, day, expected) in [
            (1969, 12, 31, -1),
            (1970, 1, 1, 0),
            (2000, 3, 1, 11_017),
            (2026, 12, 13, 20_800),
            (2024, 2, 29, 19_782),
        ] {
            let date = LocalDate::new(year, month, day);
            assert_eq!(date.to_days(), expected, "{date:?}");
            assert_eq!(LocalDate::from_days(expected), date);
        }
    }

    #[test]
    fn crosses_month_and_year_boundaries() {
        assert_eq!(
            LocalDate::new(2026, 12, 31).plus_days(1),
            LocalDate::new(2027, 1, 1)
        );
        assert_eq!(
            LocalDate::new(2024, 2, 28).plus_days(1),
            LocalDate::new(2024, 2, 29)
        );
        assert_eq!(
            LocalDate::new(2026, 3, 1).plus_days(-1),
            LocalDate::new(2026, 2, 28)
        );
    }

    #[test]
    fn rejects_impossible_dates() {
        assert!(LocalDate::new(2026, 12, 13).is_valid());
        assert!(!LocalDate::new(2026, 2, 29).is_valid());
        assert!(!LocalDate::new(2026, 13, 1).is_valid());
        assert!(!LocalDate::new(2026, 0, 1).is_valid());
        assert!(!LocalDate::new(2026, 1, 0).is_valid());
        assert!(LocalDate::new(2024, 2, 29).is_valid());
    }

    #[test]
    fn converts_between_datetime_and_unix_seconds() {
        let moment = DateTime::new(LocalDate::new(2026, 12, 13), 1, 2, 3);
        let seconds = moment.to_unix_seconds();
        assert_eq!(DateTime::from_unix_seconds(seconds), moment);
        assert_eq!(
            DateTime::from_unix_seconds(0).date,
            LocalDate::new(1970, 1, 1)
        );
        assert_eq!(
            DateTime::from_unix_seconds(-1).date,
            LocalDate::new(1969, 12, 31)
        );
        assert_eq!(DateTime::from_unix_seconds(-1).hour, 23);
    }

    #[test]
    fn formats_the_time_of_day_with_padding() {
        assert_eq!(
            DateTime::new(LocalDate::new(2026, 1, 1), 6, 5, 0).format_hh_mm(),
            "06:05"
        );
        assert_eq!(
            DateTime::new(LocalDate::new(2026, 1, 1), 17, 1, 0).format_hh_mm(),
            "17:01"
        );
    }
}
