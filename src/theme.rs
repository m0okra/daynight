//! The dark and light theme of the shell and of modern applications.
//!
//! Windows exposes no API for switching the whole desktop between light and
//! dark, so this writes the two values the Settings app writes and then tells
//! every top-level window to repaint, exactly as PowerToys Light Switch does.

use std::io;
use std::ptr;

use windows_sys::Win32::Foundation::LPARAM;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_DWMCOLORIZATIONCOLORCHANGED,
    WM_SETTINGCHANGE, WM_THEMECHANGED,
};

use crate::diagnostics;
use crate::registry;
use crate::schedule::Phase;
use crate::wide;

const PERSONALIZE_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const SYSTEM_VALUE: &str = "SystemUsesLightTheme";
const APPS_VALUE: &str = "AppsUseLightTheme";
const ACCENT_VALUE: &str = "ColorPrevalence";
const IMMERSIVE_COLOR_SET: &str = "ImmersiveColorSet";

/// How long one broadcast may wait for a window that does not answer.
const BROADCAST_TIMEOUT_MS: u32 = 5_000;

/// The theme applied for a phase.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Theme {
    Light,
    Dark,
}

impl Theme {
    /// Returns the theme that belongs to `phase`: light between sunrise and
    /// sunset, dark otherwise.
    pub fn for_phase(phase: Phase) -> Self {
        match phase {
            Phase::Day => Self::Light,
            Phase::Night => Self::Dark,
        }
    }

    /// Returns the value Windows stores for this theme.
    fn as_dword(self) -> u32 {
        match self {
            Self::Light => 1,
            Self::Dark => 0,
        }
    }
}

/// One of the two theme values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    /// The taskbar, Start menu, notification centre and window frames.
    System,
    /// Settings, File Explorer and other modern applications.
    Apps,
}

impl Target {
    const ALL: [Self; 2] = [Self::System, Self::Apps];

    fn value_name(self) -> &'static str {
        match self {
            Self::System => SYSTEM_VALUE,
            Self::Apps => APPS_VALUE,
        }
    }
}

/// The surfaces this application owns.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Targets {
    pub system: bool,
    pub apps: bool,
}

impl Targets {
    /// Returns whether at least one surface is enabled.
    pub fn any(self) -> bool {
        self.system || self.apps
    }

    fn enables(self, target: Target) -> bool {
        match target {
            Target::System => self.system,
            Target::Apps => self.apps,
        }
    }
}

/// Returns the theme currently stored for `target`.
///
/// `Ok(None)` means the value is missing, is not a DWORD, or holds something
/// other than 0 or 1; such a value is always overwritten rather than guessed.
///
/// # Errors
///
/// Returns an error when the registry cannot be read.
pub fn read(target: Target) -> io::Result<Option<Theme>> {
    let value = registry::read_dword(PERSONALIZE_KEY, target.value_name())?;
    Ok(value.and_then(decode_theme))
}

/// Applies `desired` to every enabled surface.
///
/// Each value is read first and left alone when it already holds the desired
/// theme, then read back to confirm the write. Nothing is broadcast when no
/// value changed, which is the common case on every reconciliation. A surface
/// that is not enabled is never read, written or verified.
///
/// # Errors
///
/// Returns an error when a value cannot be read or written, or when a read
/// back does not match what was written. The caller is expected to retry on
/// the next reconciliation.
pub fn apply(desired: Theme, targets: Targets, clear_accent: bool) -> io::Result<()> {
    if !targets.any() {
        return Ok(());
    }

    let mut changed = false;
    let mut mismatched = Vec::new();
    for target in Target::ALL {
        if !targets.enables(target) {
            continue;
        }
        let name = target.value_name();
        if !needs_write(read(target)?, desired) {
            diagnostics::log(&format!("{name} already {}", desired.as_dword()));
            continue;
        }
        registry::write_dword(PERSONALIZE_KEY, name, desired.as_dword())?;
        diagnostics::log(&format!("wrote {name} = {}", desired.as_dword()));
        changed = true;
        if read(target)? != Some(desired) {
            mismatched.push(name);
        }
    }

    let accent_cleared = clears_accent(targets, desired, clear_accent)
        && registry::read_dword(PERSONALIZE_KEY, ACCENT_VALUE)? != Some(0);
    if accent_cleared {
        registry::write_dword(PERSONALIZE_KEY, ACCENT_VALUE, 0)?;
        diagnostics::log("cleared ColorPrevalence for the light theme");
    }

    if changed || accent_cleared {
        broadcast_theme_change();
        if accent_cleared {
            broadcast(WM_DWMCOLORIZATIONCOLORCHANGED, 0);
        }
    }

    if mismatched.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "theme read-back mismatch for {}",
            mismatched.join(", ")
        )))
    }
}

/// Decodes a stored value into a theme, rejecting anything but 0 and 1.
fn decode_theme(value: u32) -> Option<Theme> {
    match value {
        1 => Some(Theme::Light),
        0 => Some(Theme::Dark),
        _ => None,
    }
}

/// Returns whether the stored value must be rewritten to reach `desired`.
fn needs_write(observed: Option<Theme>, desired: Theme) -> bool {
    observed != Some(desired)
}

/// Returns whether this change must also clear the accent colour.
///
/// PowerToys does this unconditionally whenever the system theme turns light;
/// here it is opt-in because it overwrites a Windows setting and never
/// restores it.
fn clears_accent(targets: Targets, desired: Theme, requested: bool) -> bool {
    requested && targets.system && desired == Theme::Light
}

/// Tells every top-level window that the theme changed.
fn broadcast_theme_change() {
    let immersive = wide::encode(IMMERSIVE_COLOR_SET);
    broadcast(WM_SETTINGCHANGE, immersive.as_ptr() as LPARAM);
    broadcast(WM_THEMECHANGED, 0);
}

/// Sends one broadcast message, giving up on windows that do not answer.
fn broadcast(message: u32, lparam: LPARAM) {
    // SAFETY: `HWND_BROADCAST` is the documented broadcast handle, the flags
    // carry no pointer data, and the string behind `lparam` stays alive for
    // the whole synchronous call. `SMTO_ABORTIFHUNG` skips windows that do not
    // answer, so one hung window cannot stall the message loop for good.
    let sent = unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            message,
            0,
            lparam,
            SMTO_ABORTIFHUNG,
            BROADCAST_TIMEOUT_MS,
            ptr::null_mut(),
        )
    };
    if sent == 0 {
        // Without a result pointer a zero return cannot be told apart from a
        // window that handled the message and returned zero, so it is never
        // treated as a failure of the theme change itself.
        diagnostics::log(&format!("theme broadcast {message} returned 0"));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ACCENT_VALUE, APPS_VALUE, SYSTEM_VALUE, Target, Targets, Theme, clears_accent,
        decode_theme, needs_write,
    };
    use crate::schedule::Phase;

    #[test]
    fn day_maps_to_light_and_night_to_dark() {
        assert_eq!(Theme::for_phase(Phase::Day), Theme::Light);
        assert_eq!(Theme::for_phase(Phase::Night), Theme::Dark);
    }

    #[test]
    fn encodes_the_documented_dword_values() {
        assert_eq!(Theme::Light.as_dword(), 1);
        assert_eq!(Theme::Dark.as_dword(), 0);
    }

    #[test]
    fn decodes_only_zero_and_one() {
        assert_eq!(decode_theme(1), Some(Theme::Light));
        assert_eq!(decode_theme(0), Some(Theme::Dark));
        assert_eq!(decode_theme(2), None);
        assert_eq!(decode_theme(u32::MAX), None);
    }

    #[test]
    fn an_unknown_or_different_value_needs_a_write() {
        assert!(needs_write(None, Theme::Light));
        assert!(needs_write(Some(Theme::Dark), Theme::Light));
    }

    #[test]
    fn a_matching_value_is_left_alone() {
        assert!(!needs_write(Some(Theme::Light), Theme::Light));
        assert!(!needs_write(Some(Theme::Dark), Theme::Dark));
    }

    #[test]
    fn reports_which_surfaces_are_owned() {
        assert!(!Targets::default().any());
        let system_only = Targets {
            system: true,
            apps: false,
        };
        assert!(system_only.any());
        assert!(system_only.enables(Target::System));
        assert!(!system_only.enables(Target::Apps));
    }

    #[test]
    fn the_accent_is_cleared_only_for_a_requested_light_system_theme() {
        let both = Targets {
            system: true,
            apps: true,
        };
        assert!(clears_accent(both, Theme::Light, true));
        assert!(!clears_accent(both, Theme::Dark, true));
        assert!(!clears_accent(both, Theme::Light, false));
        assert!(!clears_accent(
            Targets {
                system: false,
                apps: true
            },
            Theme::Light,
            true
        ));
    }

    #[test]
    fn the_value_names_match_the_documented_registry_values() {
        assert_eq!(Target::System.value_name(), "SystemUsesLightTheme");
        assert_eq!(Target::Apps.value_name(), "AppsUseLightTheme");
        assert_eq!(SYSTEM_VALUE, "SystemUsesLightTheme");
        assert_eq!(APPS_VALUE, "AppsUseLightTheme");
        assert_eq!(ACCENT_VALUE, "ColorPrevalence");
    }
}
