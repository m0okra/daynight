//! Locating the device through the Windows geolocation API.
//!
//! The flow mirrors `DetectGeoLocationAsync` in Microsoft PowerToys Light
//! Switch (MIT licensed): request access, read a position with a ten second
//! budget, validate that the coordinates are finite, and round to whole
//! degrees. No IP geolocation database or online service is involved.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator, PositionAccuracy};
use windows_future::{AsyncStatus, IAsyncOperation};

pub use crate::schedule::Location;

/// How long a single positioning attempt may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// How long the consent request may take.
///
/// The reference implementation awaits the access request without a timeout,
/// because it is a system prompt that waits for the user. This longer bound
/// only exists so a prompt that never appears cannot pin the worker thread
/// forever.
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
/// How often an async operation is polled while waiting.
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Why a positioning attempt did not produce coordinates.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LocationError {
    /// The user or policy denies location access to this application.
    Unavailable,
    /// The position was not reported within [`TIMEOUT`].
    Timeout,
    /// Another attempt is already running.
    Busy,
}

impl LocationError {
    /// Returns a short message suitable for a message box or a log line.
    pub fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "系统定位不可用：未获得定位权限",
            Self::Timeout => "系统定位超时：10 秒内未取得位置",
            Self::Busy => "正在定位中，请稍候",
        }
    }
}

impl std::fmt::Display for LocationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for LocationError {}

/// Rounds raw coordinates to whole degrees, as the reference implementation does.
///
/// One degree of latitude is about 111 km, which shifts sunrise and sunset by
/// well under a minute at mid latitudes.
pub fn round_to_degrees(latitude: f64, longitude: f64) -> Location {
    Location {
        latitude: latitude.round(),
        longitude: longitude.round(),
    }
}

/// Guards against concurrent positioning attempts.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Reads the device position on a dedicated thread and returns it rounded to
/// whole degrees.
///
/// # Errors
///
/// Returns [`LocationError::Busy`] when an attempt is already running,
/// [`LocationError::Unavailable`] when access is denied or the geolocation
/// service cannot be reached, and [`LocationError::Timeout`] when no position
/// arrives within [`TIMEOUT`].
pub fn detect() -> Result<Location, LocationError> {
    if RUNNING.swap(true, Ordering::AcqRel) {
        return Err(LocationError::Busy);
    }
    let result = thread::Builder::new()
        .name("location".to_owned())
        .spawn(detect_on_worker)
        .map_err(|_| LocationError::Unavailable)
        .and_then(|handle| handle.join().unwrap_or(Err(LocationError::Unavailable)));
    RUNNING.store(false, Ordering::Release);
    result
}

fn detect_on_worker() -> Result<Location, LocationError> {
    // The thread owns this apartment for its whole lifetime, so every WinRT
    // call below stays inside one apartment and nothing is marshalled.
    let _apartment = Apartment::enter()?;

    let access = Geolocator::RequestAccessAsync().map_err(|_| LocationError::Unavailable)?;
    let granted = wait(access, CONSENT_TIMEOUT)?
        .is_some_and(|status| status == GeolocationAccessStatus::Allowed);
    if !granted {
        return Err(LocationError::Unavailable);
    }

    let locator = Geolocator::new().map_err(|_| LocationError::Unavailable)?;
    locator
        .SetDesiredAccuracy(PositionAccuracy::Default)
        .map_err(|_| LocationError::Unavailable)?;
    let operation = locator
        .GetGeopositionAsync()
        .map_err(|_| LocationError::Unavailable)?;
    let position = wait(operation, TIMEOUT)?.ok_or(LocationError::Timeout)?;

    let point = position
        .Coordinate()
        .and_then(|coordinate| coordinate.Point())
        .and_then(|point| point.Position())
        .map_err(|_| LocationError::Timeout)?;
    if !point.Latitude.is_finite() || !point.Longitude.is_finite() {
        return Err(LocationError::Timeout);
    }
    Ok(round_to_degrees(point.Latitude, point.Longitude))
}

/// Waits for a WinRT operation, giving up after `budget`.
///
/// Polling `Status` keeps the wait bounded without a blocking primitive that
/// could not be cancelled.
fn wait<T: windows::core::RuntimeType + 'static>(
    operation: IAsyncOperation<T>,
    budget: Duration,
) -> Result<Option<T>, LocationError> {
    let deadline = Instant::now() + budget;
    loop {
        match operation.Status() {
            Ok(AsyncStatus::Completed) => {
                return operation
                    .GetResults()
                    .map(Some)
                    .map_err(|_| LocationError::Unavailable);
            }
            Ok(AsyncStatus::Started) => {
                if Instant::now() >= deadline {
                    // Best effort: the operation may already be completing.
                    let _ = operation.Cancel();
                    return Err(LocationError::Timeout);
                }
                thread::sleep(POLL_INTERVAL);
            }
            // `Error` and `Canceled` both mean no result is coming.
            _ => return Ok(None),
        }
    }
}

/// A COM apartment for the lifetime of the guard.
struct Apartment;

impl Apartment {
    fn enter() -> Result<Self, LocationError> {
        use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        // SAFETY: a null reserved pointer is documented for CoInitializeEx.
        let status = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
        // S_OK is 0 and S_FALSE is 1; both report success, and both need a
        // matching CoUninitialize.
        if status == 0 || status == 1 {
            Ok(Self)
        } else {
            Err(LocationError::Unavailable)
        }
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Com::CoUninitialize;
        // SAFETY: this guard owns exactly one successful CoInitializeEx call.
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::{LocationError, round_to_degrees};

    #[test]
    fn rounds_to_whole_degrees_like_the_reference() {
        let location = round_to_degrees(32.0116, 118.7355);
        assert_eq!(location.latitude, 32.0);
        assert_eq!(location.longitude, 119.0);
    }

    #[test]
    fn rounds_half_away_from_zero() {
        assert_eq!(round_to_degrees(32.5, 118.5).latitude, 33.0);
        assert_eq!(round_to_degrees(32.5, 118.5).longitude, 119.0);
        assert_eq!(round_to_degrees(-32.5, -118.5).latitude, -33.0);
        assert_eq!(round_to_degrees(-32.5, -118.5).longitude, -119.0);
    }

    #[test]
    fn error_messages_are_distinct() {
        assert_ne!(
            LocationError::Timeout.message(),
            LocationError::Unavailable.message()
        );
        assert!(LocationError::Timeout.message().contains("10"));
        assert_ne!(
            LocationError::Busy.message(),
            LocationError::Timeout.message()
        );
    }
}
