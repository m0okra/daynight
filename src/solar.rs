//! Sunrise and sunset times from latitude and longitude.
//!
//! This is a port of `SunCalc.cs` from Microsoft PowerToys Light Switch
//! (MIT licensed, Copyright (c) Microsoft Corporation), which implements the
//! classic sunrise equation from the Almanac for Computers. The zenith angle
//! is fixed at 90.833 degrees: 90 degrees plus 34 arc minutes of atmospheric
//! refraction plus 16 arc minutes of solar semi-diameter.
//!
//! The formula returns the time of day as fractional UTC hours. Polar days and
//! nights are reported as `None` instead of a sentinel value.

/// The official sunrise/sunset zenith angle in degrees.
pub const ZENITH_DEGREES: f64 = 90.833;

/// Sunrise and sunset as fractional UTC hours in `[0, 24)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunTimesUtc {
    pub sunrise: Option<f64>,
    pub sunset: Option<f64>,
}

/// Returns sunrise and sunset for a calendar date and a location.
///
/// The date is interpreted in the caller's own time zone; the returned hours
/// are UTC and therefore may belong to the previous or next UTC day.
pub fn sun_times_utc(
    latitude: f64,
    longitude: f64,
    year: i32,
    month: u32,
    day: u32,
) -> SunTimesUtc {
    let n1 = (275.0 * f64::from(month) / 9.0).floor() as i64;
    let n2 = ((f64::from(month) + 9.0) / 12.0).floor() as i64;
    let year = f64::from(year);
    let n3 = (1.0 + ((year - 4.0 * (year / 4.0).floor() + 2.0) / 3.0).floor()).floor() as i64;
    let n = n1 - n2 * n3 + i64::from(day) - 30;
    let longitude_hours = longitude / 15.0;

    SunTimesUtc {
        sunrise: calculate(n, longitude_hours, latitude, true),
        sunset: calculate(n, longitude_hours, latitude, false),
    }
}

fn calculate(n: i64, longitude_hours: f64, latitude: f64, is_sunrise: bool) -> Option<f64> {
    let n = n as f64;
    let t = if is_sunrise {
        n + (6.0 - longitude_hours) / 24.0
    } else {
        n + (18.0 - longitude_hours) / 24.0
    };

    // Mean anomaly of the Sun, then the true longitude.
    let mean_anomaly = 0.9856 * t - 3.289;
    let true_longitude = normalize_degrees(
        mean_anomaly
            + 1.916 * (mean_anomaly.to_radians()).sin()
            + 0.020 * (2.0 * mean_anomaly.to_radians()).sin()
            + 282.634,
    );

    // Right ascension, aligned to the quadrant of the true longitude.
    let mut right_ascension = normalize_degrees(
        (0.91764 * true_longitude.to_radians().tan())
            .atan()
            .to_degrees(),
    );
    let longitude_quadrant = (true_longitude / 90.0).floor() * 90.0;
    let ascension_quadrant = (right_ascension / 90.0).floor() * 90.0;
    right_ascension = (right_ascension + (longitude_quadrant - ascension_quadrant)) / 15.0;

    let sin_declination = 0.39782 * true_longitude.to_radians().sin();
    let cos_declination = sin_declination.asin().cos();

    let cos_hour_angle = (ZENITH_DEGREES.to_radians().cos()
        - sin_declination * latitude.to_radians().sin())
        / (cos_declination * latitude.to_radians().cos());

    // Outside `[-1, 1]` the Sun never rises or never sets on this date.
    if !(-1.0..=1.0).contains(&cos_hour_angle) {
        return None;
    }

    let hour_angle = if is_sunrise {
        360.0 - cos_hour_angle.acos().to_degrees()
    } else {
        cos_hour_angle.acos().to_degrees()
    } / 15.0;

    let local_mean_time = hour_angle + right_ascension - 0.06571 * t - 6.622;
    Some(normalize_hours(local_mean_time - longitude_hours))
}

fn normalize_degrees(angle: f64) -> f64 {
    let angle = angle % 360.0;
    if angle < 0.0 { angle + 360.0 } else { angle }
}

fn normalize_hours(hours: f64) -> f64 {
    let hours = hours % 24.0;
    if hours < 0.0 { hours + 24.0 } else { hours }
}

#[cfg(test)]
mod tests {
    use super::{SunTimesUtc, sun_times_utc};

    /// Values produced by the PowerToys reference implementation for 32N 119E.
    #[test]
    fn matches_the_powertoys_reference_for_the_target_location() {
        for (year, month, day, sunrise, sunset) in [
            (2026, 12, 13, 22.9209, 9.0087),
            (2026, 6, 21, 20.9702, 11.2167),
            (2026, 3, 20, 22.1481, 10.2512),
            (2026, 9, 23, 21.8717, 10.0061),
            (2026, 1, 1, 23.0761, 9.1731),
        ] {
            let times = sun_times_utc(32.0, 119.0, year, month, day);
            assert!(
                close(times.sunrise, sunrise),
                "{year}-{month}-{day} sunrise {times:?}"
            );
            assert!(
                close(times.sunset, sunset),
                "{year}-{month}-{day} sunset {times:?}"
            );
        }
    }

    #[test]
    fn reports_polar_night_and_polar_day_as_missing() {
        let polar_night = sun_times_utc(78.0, 15.0, 2026, 12, 21);
        assert_eq!(
            polar_night,
            SunTimesUtc {
                sunrise: None,
                sunset: None
            }
        );

        let polar_day = sun_times_utc(78.0, 15.0, 2026, 6, 21);
        assert_eq!(
            polar_day,
            SunTimesUtc {
                sunrise: None,
                sunset: None
            }
        );
    }

    #[test]
    fn keeps_results_inside_a_single_day() {
        for month in 1..=12 {
            let times = sun_times_utc(32.0, 119.0, 2026, month, 15);
            for value in [times.sunrise, times.sunset].into_iter().flatten() {
                assert!((0.0..24.0).contains(&value), "month {month}: {value}");
            }
        }
    }

    #[test]
    fn handles_negative_longitudes_and_the_southern_hemisphere() {
        let times = sun_times_utc(-33.9, -18.4, 2026, 12, 13);
        let sunrise = times.sunrise.expect("sunrise must exist");
        let sunset = times.sunset.expect("sunset must exist");
        assert!(sunrise < sunset, "{times:?}");
    }

    fn close(actual: Option<f64>, expected: f64) -> bool {
        actual.is_some_and(|value| (value - expected).abs() < 0.0001)
    }
}
