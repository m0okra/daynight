//! The on-disk configuration file.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::schedule::Location;
use crate::theme::Targets;

/// The file name of the configuration, stored next to the executable.
pub const FILE_NAME: &str = "config.toml";

/// The parsed configuration file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub location: LocationConfig,
    pub wallpaper: WallpaperConfig,
    pub state: StateConfig,
    pub theme: ThemeConfig,
}

/// The geographic position used to compute sunrise and sunset.
///
/// The default is the fallback a first run starts from: Windows is asked for a
/// position in the background and the values are replaced when it answers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LocationConfig {
    /// Degrees north of the equator.
    pub latitude: f64,
    /// Degrees east of the prime meridian.
    pub longitude: f64,
}

impl Default for LocationConfig {
    fn default() -> Self {
        Self {
            latitude: 39.9,
            longitude: 116.4,
        }
    }
}

/// The wallpapers applied for each phase.
///
/// Both entries are empty until something fills them: the first run copies the
/// current desktop wallpaper next to the executable (see `crate::provision`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WallpaperConfig {
    /// Applied between sunrise and sunset.
    pub day: PathBuf,
    /// Applied between sunset and the next sunrise.
    pub night: PathBuf,
}

/// State maintained by the tray menu.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StateConfig {
    /// Whether the wallpaper follows the Sun automatically.
    pub auto_switch: bool,
}

/// The theme surfaces maintained by the tray menu.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeConfig {
    /// Whether `SystemUsesLightTheme` follows the phase.
    pub system: bool,
    /// Whether `AppsUseLightTheme` follows the phase.
    pub apps: bool,
    /// Whether switching to light also clears `ColorPrevalence`.
    pub clear_color_prevalence: bool,
}

impl ThemeConfig {
    /// Returns the surfaces this configuration owns.
    pub fn targets(&self) -> Targets {
        Targets {
            system: self.system,
            apps: self.apps,
        }
    }
}

impl Default for StateConfig {
    fn default() -> Self {
        Self { auto_switch: true }
    }
}

impl Config {
    /// Parses a configuration from TOML text.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Renders the configuration as a commented TOML document.
    pub fn to_toml(&self) -> String {
        let mut text = String::from(
            "# daynight configuration. Changes made here take effect after a restart.\n\
             # The tray menu rewrites this file, so edit it while the app is closed.\n\n",
        );
        text.push_str(&header(
            "location",
            "Coordinates used to compute sunrise and sunset.",
        ));
        text.push_str("# \"Refresh location\" in the tray menu overwrites both values\n");
        text.push_str("# with the position reported by Windows, rounded to whole degrees.\n");
        text.push_str(&format!("latitude = {}\n", number(self.location.latitude)));
        text.push_str(&format!(
            "longitude = {}\n\n",
            number(self.location.longitude)
        ));

        text.push_str(&header("wallpaper", "Images applied for each phase."));
        text.push_str("# Applied from sunrise until sunset.\n");
        text.push_str(&format!("day = {}\n", string(&self.wallpaper.day)));
        text.push_str("# Applied from sunset until the next sunrise.\n");
        text.push_str(&format!("night = {}\n\n", string(&self.wallpaper.night)));

        text.push_str(&header("state", "Maintained by the tray menu."));
        text.push_str("# Set to false to stop following the Sun.\n");
        text.push_str(&format!("auto_switch = {}\n", self.state.auto_switch));

        text.push_str(&header(
            "theme",
            "Dark and light theme targets maintained by the tray menu.",
        ));
        text.push_str("# Set to true to follow the Sun: light at sunrise, dark at sunset.\n");
        text.push_str("# The taskbar, Start menu, notification centre and window frames.\n");
        text.push_str(&format!("system = {}\n", self.theme.system));
        text.push_str("# Settings, File Explorer and other modern applications.\n");
        text.push_str(&format!("apps = {}\n", self.theme.apps));
        text.push_str("# Optional: also clear ColorPrevalence when switching to light.\n");
        text.push_str("# This overwrites a Windows setting and is never restored.\n");
        text.push_str(&format!(
            "clear_color_prevalence = {}\n",
            self.theme.clear_color_prevalence
        ));
        text
    }

    /// Returns the configured location.
    pub fn location(&self) -> Location {
        Location::new(self.location.latitude, self.location.longitude)
    }

    /// Reads the configuration from `path`.
    pub fn load(path: &Path) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        Self::from_toml(&text).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {error}", path.display()),
            )
        })
    }

    /// Writes the configuration to `path` through a temporary file and a
    /// rename, so a reader never observes a half-written document.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let temporary = path.with_extension("toml.tmp");
        {
            let mut file = fs::File::create(&temporary)?;
            file.write_all(self.to_toml().as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(&temporary, path)
    }
}

fn header(name: &str, purpose: &str) -> String {
    format!("# {purpose}\n[{name}]\n")
}

fn number(value: f64) -> String {
    if value == value.trunc() && value.is_finite() {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

fn string(path: &Path) -> String {
    // Single-quoted TOML literals keep Windows separators unescaped. The
    // literal form cannot contain a single quote, so fall back to a basic
    // string for paths that do.
    let text = path.to_string_lossy();
    if text.contains('\'') {
        toml::Value::String(text.into_owned()).to_string()
    } else {
        format!("'{text}'")
    }
}

#[cfg(test)]
mod tests {
    use super::Config;
    use std::path::PathBuf;

    #[test]
    fn defaults_leave_the_wallpapers_to_the_first_run() {
        let config = Config::default();
        // The coordinates are the fallback a first run starts from, and the
        // wallpapers are filled in by the provisioning step.
        assert_eq!(config.location.latitude, 39.9);
        assert_eq!(config.location.longitude, 116.4);
        assert_eq!(config.wallpaper.day, PathBuf::new());
        assert_eq!(config.wallpaper.night, PathBuf::new());
        assert!(config.state.auto_switch);
        assert_eq!(config.theme, super::ThemeConfig::default());
    }

    #[test]
    fn round_trips_a_configuration_with_the_theme_enabled() {
        let mut config = Config::default();
        config.theme.system = true;
        config.theme.apps = true;
        config.theme.clear_color_prevalence = true;
        let parsed = Config::from_toml(&config.to_toml()).expect("generated TOML must parse");
        assert_eq!(parsed, config);
    }

    #[test]
    fn parses_a_configuration_without_a_theme_section() {
        let parsed = Config::from_toml(
            "[location]\nlatitude = 1.0\nlongitude = 2.0\n\n[state]\nauto_switch = false\n",
        )
        .expect("must parse");
        assert_eq!(parsed.theme, super::ThemeConfig::default());
        assert!(!parsed.theme.targets().any());
    }

    #[test]
    fn rejects_unknown_theme_keys_so_typos_do_not_pass_silently() {
        assert!(Config::from_toml("[theme]\nsystm = true\n").is_err());
    }

    #[test]
    fn emits_the_theme_section() {
        let text = Config::default().to_toml();
        assert!(text.contains("[theme]"), "{text}");
        assert!(text.contains("system = false"), "{text}");
        assert!(text.contains("apps = false"), "{text}");
        assert!(text.contains("clear_color_prevalence = false"), "{text}");
    }

    #[test]
    fn round_trips_through_toml() {
        let config = Config::default();
        let parsed = Config::from_toml(&config.to_toml()).expect("generated TOML must parse");
        assert_eq!(parsed, config);
    }

    #[test]
    fn writes_windows_paths_without_escaping_separators() {
        let mut config = Config::default();
        config.wallpaper.day = PathBuf::from(r"C:\Files\daynight\day.png");
        config.wallpaper.night = PathBuf::from(r"C:\Files\daynight\night.jpg");
        let text = config.to_toml();
        assert!(text.contains(r"day = 'C:\Files\daynight\day.png'"));
        assert!(text.contains(r"night = 'C:\Files\daynight\night.jpg'"));
        assert!(!text.contains(r"\\Files"));
    }

    #[test]
    fn quotes_paths_that_contain_an_apostrophe() {
        let mut config = Config::default();
        config.wallpaper.day = PathBuf::from(r"C:\Users\O'Brien\day.png");
        let parsed = Config::from_toml(&config.to_toml()).expect("generated TOML must parse");
        assert_eq!(parsed.wallpaper.day, config.wallpaper.day);
    }

    #[test]
    fn fills_in_missing_sections_from_the_defaults() {
        let parsed = Config::from_toml("[state]\nauto_switch = false\n").expect("must parse");
        assert!(!parsed.state.auto_switch);
        assert_eq!(parsed.location, super::LocationConfig::default());
        assert_eq!(parsed.wallpaper, super::WallpaperConfig::default());
    }

    #[test]
    fn rejects_unknown_keys_so_typos_do_not_pass_silently() {
        assert!(Config::from_toml("latittude = 1.0\n").is_err());
        assert!(Config::from_toml("[state]\nauto_swich = false\n").is_err());
    }

    #[test]
    fn rejects_malformed_documents() {
        assert!(Config::from_toml("[location\nlatitude = 1\n").is_err());
        assert!(Config::from_toml("latitude = \"north\"\n").is_err());
    }

    #[test]
    fn keeps_a_location_at_the_origin() {
        let parsed =
            Config::from_toml("[location]\nlatitude = 0.0\nlongitude = 0.0\n").expect("must parse");
        assert_eq!(parsed.location().latitude, 0.0);
        assert_eq!(parsed.location().longitude, 0.0);
    }

    #[test]
    fn formats_whole_degrees_with_one_decimal() {
        let mut config = Config::default();
        config.location.latitude = 32.0;
        config.location.longitude = 119.0;
        let text = config.to_toml();
        assert!(text.contains("latitude = 32.0"));
        assert!(text.contains("longitude = 119.0"));
    }

    #[test]
    fn saves_and_loads_through_a_real_file() {
        let directory =
            std::env::temp_dir().join(format!("daynight-config-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp directory");
        let path = directory.join(super::FILE_NAME);
        let config = Config::default();
        config.save(&path).expect("save must succeed");
        assert_eq!(Config::load(&path).expect("load must succeed"), config);
        assert!(
            !path.with_extension("toml.tmp").exists(),
            "the temporary file must be gone"
        );
        std::fs::remove_dir_all(&directory).ok();
    }

    #[test]
    fn load_reports_the_path_of_an_invalid_file() {
        let directory =
            std::env::temp_dir().join(format!("daynight-config-bad-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("temp directory");
        let path = directory.join(super::FILE_NAME);
        std::fs::write(&path, "[location\n").expect("write");
        let error = Config::load(&path).expect_err("invalid TOML must fail");
        assert!(error.to_string().contains("config.toml"), "{error}");
        std::fs::remove_dir_all(&directory).ok();
    }
}
