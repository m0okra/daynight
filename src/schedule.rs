//! Which wallpaper phase applies right now, and when the next change is due.

use std::io;

use crate::clock::TimeZoneRules;
use crate::date::{DateTime, LocalDate};
use crate::solar::sun_times_utc;

/// Days searched backwards from the current local date when resolving the
/// phase that is already in effect.
const SEARCH_DAYS_BACK: i64 = 2;
/// Days searched forwards when looking for the next change. A week covers
/// locations where a polar day or night suppresses transitions.
const SEARCH_DAYS_FORWARD: i64 = 7;

/// The wallpaper phase selected by the position of the Sun.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    /// Between sunrise and sunset.
    Day,
    /// Between sunset and the next sunrise.
    Night,
}

/// A scheduled change of phase at an absolute instant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Transition {
    /// POSIX timestamp in seconds.
    pub at: i64,
    /// The phase that starts at `at`.
    pub to: Phase,
}

/// A geographic position used for the sunrise and sunset calculation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Location {
    pub latitude: f64,
    pub longitude: f64,
}

impl Location {
    /// Returns the location when the coordinates are finite, inside the valid
    /// range, and not the `(0, 0)` placeholder that means "not configured".
    pub fn new(latitude: f64, longitude: f64) -> Option<Self> {
        let usable = latitude.is_finite()
            && longitude.is_finite()
            && (-90.0..=90.0).contains(&latitude)
            && (-180.0..=180.0).contains(&longitude)
            && !(latitude == 0.0 && longitude == 0.0);
        usable.then_some(Self {
            latitude,
            longitude,
        })
    }
}

/// The result of evaluating the schedule at one instant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evaluation {
    /// The phase in effect, or `None` when no transition could be found.
    pub phase: Option<Phase>,
    /// The next change, or `None` when none could be found.
    pub next: Option<Transition>,
}

/// Returns the phase in effect at `now` and the next scheduled change.
pub fn evaluate(
    rules: &impl TimeZoneRules,
    location: Location,
    now: i64,
) -> io::Result<Evaluation> {
    let local = rules.utc_to_local(DateTime::from_unix_seconds(now))?;
    let mut phase: Option<Transition> = None;
    let mut next: Option<Transition> = None;
    for offset in -SEARCH_DAYS_BACK..=SEARCH_DAYS_FORWARD {
        for candidate in transitions_for(rules, location, local.date.plus_days(offset))?
            .into_iter()
            .flatten()
        {
            if candidate.at <= now {
                if phase.is_none_or(|current| candidate.at > current.at) {
                    phase = Some(candidate);
                }
            } else if next.is_none_or(|current| candidate.at < current.at) {
                next = Some(candidate);
            }
        }
    }
    Ok(Evaluation {
        phase: phase.map(|transition| transition.to),
        next,
    })
}

/// Returns the sunrise and sunset instants whose local date is `date`.
fn transitions_for(
    rules: &impl TimeZoneRules,
    location: Location,
    date: LocalDate,
) -> io::Result<[Option<Transition>; 2]> {
    let times = sun_times_utc(
        location.latitude,
        location.longitude,
        date.year,
        date.month,
        date.day,
    );
    let sunrise = match times.sunrise {
        Some(hours) => resolve(rules, date, hours)?,
        None => None,
    };
    let sunset = match times.sunset {
        Some(hours) => resolve(rules, date, hours)?,
        None => None,
    };
    Ok([
        sunrise.map(|at| Transition { at, to: Phase::Day }),
        sunset.map(|at| Transition {
            at,
            to: Phase::Night,
        }),
    ])
}

/// Pins a fractional UTC hour to the absolute instant whose local date is
/// `date`.
///
/// The sunrise equation yields a time of day, not an instant: at 119 degrees
/// east the local sunrise of 2026-12-13 is 22:55 UTC on 2026-12-12. Trying the
/// neighbouring UTC dates and keeping the one that converts back to `date`
/// removes the ambiguity without assuming a time zone offset.
///
/// The split into hours and minutes mirrors the reference implementation
/// exactly, including its truncation instead of rounding, so both agree to the
/// minute.
fn resolve(rules: &impl TimeZoneRules, date: LocalDate, hours: f64) -> io::Result<Option<i64>> {
    let whole_hours = hours.floor();
    let mut hour = whole_hours as i64;
    let mut minute = ((hours - whole_hours) * 60.0) as i64;
    if minute == 60 {
        minute = 0;
        hour = (hour + 1) % 24;
    }
    let seconds_of_day = hour * 3_600 + minute * 60;
    for offset in [-1, 0, 1] {
        let candidate = (date.to_days() + offset) * 86_400 + seconds_of_day;
        let local = rules.utc_to_local(DateTime::from_unix_seconds(candidate))?;
        if local.date == date {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{Evaluation, Location, Phase, Transition, evaluate};
    use crate::clock::FixedOffset;
    use crate::date::{DateTime, LocalDate};

    const CHINA: FixedOffset = FixedOffset {
        offset_seconds: 8 * 3_600,
    };
    const TARGET: Location = Location {
        latitude: 32.0,
        longitude: 119.0,
    };

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> i64 {
        DateTime::new(LocalDate::new(year, month, day), hour, minute, 0).to_unix_seconds()
            - CHINA.offset_seconds
    }

    #[test]
    fn rejects_the_placeholder_and_out_of_range_coordinates() {
        assert!(Location::new(32.0, 119.0).is_some());
        assert!(Location::new(-90.0, 180.0).is_some());
        assert!(Location::new(0.0, 0.0).is_none());
        assert!(Location::new(90.1, 0.0).is_none());
        assert!(Location::new(0.0, -180.1).is_none());
        assert!(Location::new(f64::NAN, 119.0).is_none());
        assert!(Location::new(32.0, f64::INFINITY).is_none());
    }

    #[test]
    fn resolves_the_documented_winter_day() {
        let evaluation = evaluate(&CHINA, TARGET, at(2026, 12, 13, 12, 0)).expect("evaluation");
        assert_eq!(evaluation.phase, Some(Phase::Day));
        let next = evaluation.next.expect("a next transition must exist");
        assert_eq!(next.to, Phase::Night);
        assert_eq!(next.at, at(2026, 12, 13, 17, 0));
    }

    #[test]
    fn reports_night_before_sunrise_and_day_after_it() {
        let before = evaluate(&CHINA, TARGET, at(2026, 12, 13, 1, 0)).expect("evaluation");
        assert_eq!(before.phase, Some(Phase::Night));
        assert_eq!(
            before.next,
            Some(Transition {
                at: at(2026, 12, 13, 6, 55),
                to: Phase::Day,
            })
        );

        let after = evaluate(&CHINA, TARGET, at(2026, 12, 13, 7, 0)).expect("evaluation");
        assert_eq!(after.phase, Some(Phase::Day));
    }
    #[test]
    fn treats_the_transition_instant_as_the_start_of_the_new_phase() {
        let sunrise = evaluate(&CHINA, TARGET, at(2026, 12, 13, 6, 55)).expect("evaluation");
        assert_eq!(sunrise.phase, Some(Phase::Day));

        let sunset = evaluate(&CHINA, TARGET, at(2026, 12, 13, 17, 0)).expect("evaluation");
        assert_eq!(sunset.phase, Some(Phase::Night));
    }

    #[test]
    fn spans_midnight_into_the_next_day() {
        let evening = evaluate(&CHINA, TARGET, at(2026, 12, 13, 23, 30)).expect("evaluation");
        assert_eq!(evening.phase, Some(Phase::Night));
        let next = evening.next.expect("a next transition must exist");
        assert_eq!(next.to, Phase::Day);
        assert_eq!(next.at, at(2026, 12, 14, 6, 55));
    }

    #[test]
    fn spans_the_new_year() {
        let evening = evaluate(&CHINA, TARGET, at(2026, 12, 31, 23, 0)).expect("evaluation");
        assert_eq!(evening.phase, Some(Phase::Night));
        assert_eq!(evening.next.map(|next| next.to), Some(Phase::Day));
        assert_eq!(evening.next.map(|next| next.at), Some(at(2027, 1, 1, 7, 4)));
    }

    #[test]
    fn matches_the_reference_summer_day() {
        let noon = evaluate(&CHINA, TARGET, at(2026, 6, 21, 12, 0)).expect("evaluation");
        assert_eq!(noon.phase, Some(Phase::Day));
        let next = noon.next.expect("a next transition must exist");
        assert_eq!(next.to, Phase::Night);
        assert_eq!(next.at, at(2026, 6, 21, 19, 13));
    }

    #[test]
    fn reports_no_schedule_inside_a_polar_night() {
        let polar = Location {
            latitude: 78.0,
            longitude: 15.0,
        };
        let evaluation = evaluate(&CHINA, polar, at(2026, 12, 21, 12, 0)).expect("evaluation");
        assert_eq!(
            evaluation,
            Evaluation {
                phase: None,
                next: None
            }
        );
    }

    #[test]
    fn works_for_a_western_hemisphere_location() {
        let zone = FixedOffset {
            offset_seconds: -5 * 3_600,
        };
        let cape_town = Location {
            latitude: -33.9,
            longitude: 18.4,
        };
        let evaluation = evaluate(&zone, cape_town, at(2026, 12, 13, 12, 0)).expect("evaluation");
        assert_eq!(evaluation.phase, Some(Phase::Day));
        let next = evaluation.next.expect("a next transition must exist");
        assert_eq!(next.to, Phase::Night);
    }
}
